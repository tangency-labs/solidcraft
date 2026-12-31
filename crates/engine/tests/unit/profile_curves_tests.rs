//! Profiles picked by the curves around them stay the same region when a parameter moves the
//! sketch, where a pick by point can land in another region.

use cad_geom::det::DetMath;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::MeshGeom;

use crate::Session;
use solidcraft_doc::{FeatureKind, ProfileSel};

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn volumes(s: &Session) -> Vec<f64> {
    s.model.state().bodies.iter().map(|b| b.body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-2)).unwrap().measure().volume).collect()
}

fn last_error(s: &Session) -> Option<String> {
    let id = s.doc.features.last().unwrap().id;
    s.model.result(id).and_then(|r| r.error.clone())
}

/// A 60 × 20 tray split in two by a divider `split` mm from its left side: the left bay is
/// bounded by the left side, the divider and the pieces of the bottom and top the divider cuts.
fn tray() -> Session {
    let mut s = crate::session();
    run(&mut s, "parameters.change", json!({"name": "split", "expression": "30 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Tray"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [60, 0], [60, 20], [0, 20]], "closed": true, "ids": ["bottom", "right", "top", "left"]}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["bottom", "right", "top", "left"]}));
    run(&mut s, "sketch.line", json!({"points": [[30, 0], [30, 20]], "ids": ["div"]}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "div.start", "b": "bottom"}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "div.end", "b": "top"}));
    run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": "div"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["left", "div"], "value": "split"}));
    run(&mut s, "sketch.finish", json!({}));
    s
}

fn extrude_kind(s: &Session) -> ProfileSel {
    match &s.doc.features.last().unwrap().kind {
        FeatureKind::Extrude { profiles, .. } => profiles.clone(),
        k => panic!("{k:?}"),
    }
}

/// The user's case: the left bay picked by its curves keeps extruding the left bay when
/// `split` moves the divider past the old pick point; a pick by that point (as a design saved
/// before picks were stored by curves holds it) silently extrudes the right bay instead.
#[test]
fn a_profile_picked_by_curves_follows_a_parameter_change() {
    let mut s = tray();
    run(&mut s, "solid.extrude", json!({"sketch": "Tray", "profiles": [{"curves": ["left", "bottom", "div", "top"]}], "distance": 10}));
    let v = volumes(&s);
    assert_eq!(v.len(), 1);
    assert!((v[0] - 30.0 * 20.0 * 10.0).abs() < 1.0, "{v:?}");
    run(&mut s, "parameters.change", json!({"name": "split", "expression": "20 mm"}));
    assert_eq!(last_error(&s), None);
    let v = volumes(&s);
    assert!((v[0] - 20.0 * 20.0 * 10.0).abs() < 1.0, "still the left bay, now 20 wide: {v:?}");

    // The same bay picked by a point (25, 10), stored as a point.
    let mut s = tray();
    run(&mut s, "solid.extrude", json!({"sketch": "Tray", "profiles": [{"point": [25, 10]}], "distance": 10}));
    let id = s.doc.features.last().unwrap().id;
    if let Some(f) = s.doc_mut().feature_mut(id)
        && let FeatureKind::Extrude { profiles, .. } = &mut f.kind
    {
        *profiles = ProfileSel::Points { points: vec![solidcraft_kernel::api::record::Vec2::new(25.0, 10.0)] };
    }
    s.refresh();
    assert!((volumes(&s)[0] - 6000.0).abs() < 1.0);
    run(&mut s, "parameters.change", json!({"name": "split", "expression": "20 mm"}));
    let v = volumes(&s);
    assert!((v[0] - 40.0 * 20.0 * 10.0).abs() < 1.0, "the point now sits in the right bay: {v:?}");
}

/// A pick by point is stored by the curves around the picked profile, so it follows too.
#[test]
fn a_point_pick_is_stored_by_curves() {
    let mut s = tray();
    run(&mut s, "solid.extrude", json!({"sketch": "Tray", "profiles": [{"point": [25, 10]}], "distance": 10}));
    let ProfileSel::Curves { loops, .. } = extrude_kind(&s) else { panic!("{:?}", extrude_kind(&s)) };
    let mut ids = loops[0].clone();
    ids.sort();
    assert_eq!(ids, ["bottom", "div", "left", "top"]);
    run(&mut s, "parameters.change", json!({"name": "split", "expression": "20 mm"}));
    assert_eq!(last_error(&s), None);
    assert!((volumes(&s)[0] - 4000.0).abs() < 1.0, "{:?}", volumes(&s));
}

/// The parabola y = x² as a conic (rho 0.5 between (-6, 36) and (6, 36) with its tangents
/// meeting at (0, -36)), fixed, and a chord across it `h` above its vertex: the region between
/// them has the area 4/3 h^(3/2), and the chord uses a part of the conic only.
fn parabola_and_chord() -> Session {
    let mut s = crate::session();
    run(&mut s, "parameters.change", json!({"name": "h", "expression": "4 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Bowl"}));
    run(&mut s, "sketch.conic", json!({"start": [-6, 36], "end": [6, 36], "apex": [0, -36], "rho": 0.5, "connect": false}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["n1.start", "n1.end", "n1.apex"]}));
    run(&mut s, "sketch.line", json!({"points": [[-2, 4], [2, 4]], "ids": ["chord"]}));
    run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": "chord", "mode": "horizontal"}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "chord.start", "b": "n1"}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "chord.end", "b": "n1"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["origin", "chord.start"], "type": "vertical", "value": "h"}));
    s
}

/// The loop the last feature saved.
fn saved_loop(s: &Session) -> Vec<String> {
    let ProfileSel::Curves { loops, .. } = extrude_kind(s) else { panic!("{:?}", extrude_kind(s)) };
    loops[0].clone()
}

/// How many spans of curve `id` lie on the outer loop of each profile of the first sketch.
fn spans(s: &Session, id: &str) -> Vec<usize> {
    s.model.state().sketches[0].profiles.iter().map(|p| p.outer_curves.iter().filter(|c| *c == id).count()).collect()
}

/// The bodies' exact volumes: a region bounded by a conic or a spline is off by the chord error
/// in [`volumes`].
fn exact_volumes(s: &Session) -> Vec<f64> {
    s.model.state().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).collect()
}

/// A vertical line `id` at x = 1 from the parabola up to the chord, in the sketch being edited.
fn line_at_x1(s: &mut Session, id: &str) {
    run(s, "sketch.line", json!({"points": [[1, 1], [1, 4]], "ids": [id]}));
    run(s, "sketch.constraint.horizontal_vertical", json!({"line": id, "mode": "vertical"}));
    run(s, "sketch.constraint.coincident", json!({"a": format!("{id}.start"), "b": "n1"}));
    run(s, "sketch.constraint.coincident", json!({"a": format!("{id}.end"), "b": "chord"}));
    run(s, "sketch.dimension", json!({"entities": ["origin", format!("{id}.start")], "type": "horizontal", "value": "1 mm"}));
}

/// The parabola and chord, with a wall from the parabola at x = 1 up to the chord: both sides
/// of it are bounded by the conic, the chord and the wall, the left side by more of the conic.
fn parabola_chord_and_wall() -> Session {
    let mut s = parabola_and_chord();
    line_at_x1(&mut s, "wall");
    run(&mut s, "sketch.finish", json!({}));
    s
}

/// A point pick of the region a part of a conic and a chord bound is saved as those two curves,
/// once each, although the loop has the conic once per span it is flattened into. A parameter
/// that moves the chord changes how many spans lie on the loop, and the feature still extrudes
/// that region (saved span by span, it failed with "no profile of Bowl is bounded by exactly").
#[test]
fn a_point_pick_bounded_by_part_of_a_conic_follows_a_parameter_change() {
    let mut s = parabola_and_chord();
    run(&mut s, "sketch.finish", json!({}));
    let before = spans(&s, "n1");
    assert!(before.iter().all(|n| *n > 1), "the conic must be in several spans to show the case: {before:?}");
    run(&mut s, "solid.extrude", json!({"sketch": "Bowl", "profiles": [{"point": [0, 3]}], "distance": 3}));
    let mut saved = saved_loop(&s);
    saved.sort();
    assert_eq!(saved, ["chord", "n1"]);
    let v = exact_volumes(&s);
    assert!((v[0] - 4.0 / 3.0 * 8.0 * 3.0).abs() < 1e-3, "4/3 x 4^1.5 x 3 = 32: {v:?}");
    run(&mut s, "parameters.change", json!({"name": "h", "expression": "25 mm"}));
    assert_ne!(spans(&s, "n1"), before, "the change must move the number of spans on the loop");
    assert_eq!(last_error(&s), None);
    let v = exact_volumes(&s);
    assert!((v[0] - 4.0 / 3.0 * 125.0 * 3.0).abs() < 1e-3, "4/3 x 25^1.5 x 3 = 500: {v:?}");
}

/// A pick of the conic and chord region saved by those curves once each falls back as a loop of
/// lines, arcs and circles does: a line drawn across the region from the conic to the chord cuts
/// it in two, and the feature extrudes both halves, the region that was picked.
#[test]
fn a_point_pick_bounded_by_part_of_a_conic_falls_back_when_a_line_cuts_it() {
    let mut s = parabola_and_chord();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Bowl", "profiles": [{"point": [0, 3]}], "distance": 3}));
    run(&mut s, "sketch.edit", json!({"sketch": "Bowl"}));
    line_at_x1(&mut s, "split");
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(s.model.state().sketches[0].profiles.len(), 2, "the line cuts the region in two");
    assert_eq!(last_error(&s), None);
    let v: f64 = exact_volumes(&s).iter().sum();
    assert!((v - 32.0).abs() < 1e-3, "both halves, 4/3 x 4^1.5 x 3 = 32: {v}");
}

/// The same for a part of a spline: a fixed spline through five points of y = x² and a chord
/// with its ends on it, `h` above its vertex. After the chord moves, the feature extrudes the
/// region a fresh pick by point finds.
#[test]
fn a_point_pick_bounded_by_part_of_a_spline_follows_a_parameter_change() {
    let mut s = crate::session();
    run(&mut s, "parameters.change", json!({"name": "h", "expression": "4 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Bowl"}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[-6, 36], [-3, 9], [0, 0], [3, 9], [6, 36]]}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["s1"]}));
    run(&mut s, "sketch.line", json!({"points": [[-2, 4], [2, 4]], "ids": ["chord"]}));
    run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": "chord", "mode": "horizontal"}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "chord.start", "b": "s1"}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "chord.end", "b": "s1"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["origin", "chord.start"], "type": "vertical", "value": "h"}));
    run(&mut s, "sketch.finish", json!({}));
    let at = |s: &Session| spans(s, "s1").into_iter().max().unwrap_or(0);
    let before = at(&s);
    assert!(before > 1, "the spline must be in several spans to show the case: {before}");
    run(&mut s, "solid.extrude", json!({"sketch": "Bowl", "profiles": [{"point": [0, 3]}], "distance": 3}));
    let mut saved = saved_loop(&s);
    saved.sort();
    assert_eq!(saved, ["chord", "s1"]);
    run(&mut s, "parameters.change", json!({"name": "h", "expression": "25 mm"}));
    assert_ne!(at(&s), before, "the change must move the number of spans on the loop");
    assert_eq!(last_error(&s), None);
    run(&mut s, "solid.extrude", json!({"sketch": "Bowl", "profiles": [{"point": [0, 3]}], "distance": 3, "operation": "new"}));
    let v = exact_volumes(&s);
    assert_eq!(v.len(), 2, "{v:?}");
    assert!(v[0] > 100.0 && (v[0] - v[1]).abs() < 1e-9 * v[1], "the region below the moved chord: {v:?}");
}

/// A design saved with the conic span by span, as picks were saved before: after the same change
/// no region has those spans, and the pick is the error it was, not a guess.
#[test]
fn a_pick_saved_span_by_span_keeps_its_exact_meaning() {
    let mut s = parabola_and_chord();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Bowl", "profiles": [{"point": [0, 3]}], "distance": 3}));
    let spans_saved = s.model.state().sketches[0].profiles[0].outer_curves.clone();
    assert!(spans_saved.iter().filter(|id| *id == "n1").count() > 1, "{spans_saved:?}");
    let id = s.doc.features.last().unwrap().id;
    if let Some(f) = s.doc_mut().feature_mut(id)
        && let FeatureKind::Extrude { profiles, .. } = &mut f.kind
    {
        *profiles = ProfileSel::Curves { loops: vec![spans_saved], sides: Vec::new(), holes: Vec::new(), beside: Vec::new() };
    }
    s.refresh();
    assert_eq!(last_error(&s), None, "as saved, the spans still name the region");
    run(&mut s, "parameters.change", json!({"name": "h", "expression": "25 mm"}));
    let error = last_error(&s).expect("no region has the saved spans");
    assert!(error.contains("no profile of Bowl is bounded by exactly"), "{error}");
}

/// A quarter disc closed by a spline `s1`, and a spline `s2` that ends at the arc's corner,
/// tangent to it from outside. Before #20246 the loop ran through a hairline span of `s2` there,
/// and a pick saved span by span named it once (#25597). The profile search no longer takes that
/// detour, so the saved spans less `s2` are the region: the pick falls back to it, with a note.
/// A curve the sketch does not have is no such span, and stays an error.
#[test]
fn a_span_pick_saved_with_a_hairline_spline_span_falls_back_without_it() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Quarter"}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [10, 0], "end": [0, 10]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]]}));
    run(&mut s, "sketch.spline.control_point", json!({"points": [[0, 10], [-1, 6], [-1, 4], [0, 0]], "connect": false}));
    let tangent = [[7.075556, 8.034845], [8.964569, 5.783607], [10.0, 2.938783], [10.0, 0.0]];
    run(&mut s, "sketch.spline.control_point", json!({"points": tangent, "connect": false}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Quarter", "profiles": [{"point": [3, 3]}], "distance": 2}));
    let built = exact_volumes(&s);
    let profiles = &s.model.state().sketches[0].profiles;
    assert_eq!(profiles.len(), 1, "no hairline region beside the corner");
    let now = profiles[0].outer_curves.clone();
    assert!(!now.contains(&"s2".to_string()) && now.iter().filter(|id| *id == "s1").count() > 1, "{now:?}");
    let id = s.doc.features.last().unwrap().id;
    let pick = |s: &mut Session, extra: &str| {
        let mut saved = now.clone();
        saved.push(extra.into());
        if let Some(f) = s.doc_mut().feature_mut(id)
            && let FeatureKind::Extrude { profiles, .. } = &mut f.kind
        {
            *profiles = ProfileSel::Curves { loops: vec![saved], sides: Vec::new(), holes: Vec::new(), beside: Vec::new() };
        }
        s.refresh();
    };
    pick(&mut s, "s2");
    assert_eq!(last_error(&s), None);
    let warning = s.model.result(id).and_then(|r| r.warning.clone()).unwrap_or_default();
    assert!(warning.contains("`s2`"), "{warning}");
    let v = exact_volumes(&s);
    assert!(v.len() == 1 && (v[0] - built[0]).abs() < 1e-9 * built[0], "{v:?} vs {built:?}");
    pick(&mut s, "s3");
    let error = last_error(&s).expect("a curve the sketch lacks is no dropped span");
    assert!(error.contains("no profile of Quarter is bounded by exactly"), "{error}");
}

/// A loop of lines and arcs that lists a curve twice (a circle's two arcs on a band across it)
/// keeps its saved form: an analytic loop is read as its curves whatever the pieces already.
#[test]
fn an_analytic_pick_is_saved_piece_by_piece_as_before() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Band"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}));
    run(&mut s, "sketch.line", json!({"points": [[-20, -3], [20, -3]], "ids": ["low"]}));
    run(&mut s, "sketch.line", json!({"points": [[-20, 3], [20, 3]], "ids": ["high"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Band", "profiles": [{"point": [0, 0]}], "distance": 10}));
    let saved = saved_loop(&s);
    let circle: Vec<&String> = saved.iter().filter(|id| !["low", "high"].contains(&id.as_str())).collect();
    assert!(circle.len() == 2 && circle[0] == circle[1], "the circle once for each of its arcs: {saved:?}");
    assert_eq!(last_error(&s), None);
}

/// A loop with the output of a free-form offset keeps its spans as saved: a spline arch, its
/// offset 1 mm inside, and two lines across both bound a strip, picked by a point in it.
#[test]
fn a_pick_with_an_offset_output_is_saved_span_by_span_as_before() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Arch"}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[-10, 0], [-5, 8], [0, 10], [5, 8], [10, 0]]}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["s1"]}));
    run(&mut s, "sketch.offset", json!({"curves": ["s1"], "distance": 1, "side": [0, 0], "chain": false}));
    run(&mut s, "sketch.line", json!({"points": [[-3, 0], [-3, 15]], "ids": ["west"]}));
    run(&mut s, "sketch.line", json!({"points": [[3, 0], [3, 15]], "ids": ["east"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Arch", "profiles": [{"point": [0, 9.5]}], "distance": 2}));
    let saved = saved_loop(&s);
    let repeated = saved.iter().any(|id| saved.iter().filter(|other| *other == id).count() > 1);
    assert!(repeated, "saved span by span: {saved:?}");
    assert!(saved.iter().any(|id| !["s1", "west", "east"].contains(&id.as_str())), "with the offset output: {saved:?}");
}

/// The same with the output of an analytic offset: a spline arch, a line across it and the line's
/// offset 1 mm above bound a strip, picked by a point in it; the arch stays span by span.
#[test]
fn a_pick_with_an_analytic_offset_output_is_saved_span_by_span_as_before() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Arch"}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[-10, 0], [-5, 8], [0, 10], [5, 8], [10, 0]]}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["s1"]}));
    run(&mut s, "sketch.line", json!({"points": [[-12, 5], [12, 5]], "ids": ["base"]}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["base"]}));
    run(&mut s, "sketch.offset", json!({"curves": ["base"], "distance": 1, "side": [0, 7], "chain": false}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Arch", "profiles": [{"point": [0, 5.5]}], "distance": 2}));
    let saved = saved_loop(&s);
    assert!(saved.iter().filter(|id| *id == "s1").count() > 1, "the arch saved span by span: {saved:?}");
    assert!(saved.iter().any(|id| !["s1", "base"].contains(&id.as_str())), "with the offset output: {saved:?}");
}

/// Two regions bounded by the same curves are told apart by their span counts, so the pick keeps
/// them. When the counts move, the order of the curves round each region still tells them apart:
/// the left side runs conic, wall, chord and the right side conic, chord, wall. The pick follows
/// the left side, no guess.
#[test]
fn a_span_pick_between_two_regions_of_the_same_curves_follows_their_order() {
    let mut s = parabola_chord_and_wall();
    run(&mut s, "solid.extrude", json!({"sketch": "Bowl", "profiles": [{"point": [-1, 3]}], "distance": 3}));
    let saved = saved_loop(&s);
    assert!(saved.iter().filter(|id| *id == "n1").count() > 1, "saved span by span: {saved:?}");
    // Left of the wall: the integral of 4 - x² from -2 to 1 is 9.
    let v = exact_volumes(&s);
    assert!((v[0] - 27.0).abs() < 1e-3, "{v:?}");
    run(&mut s, "parameters.change", json!({"name": "h", "expression": "25 mm"}));
    let now = spans(&s, "n1");
    assert!(!now.contains(&saved.iter().filter(|id| *id == "n1").count()), "no region has the saved spans: {now:?}");
    assert_eq!(last_error(&s), None, "the left side is the one region with the saved order");
    // The integral of 25 - x² from -5 to 1 is 108.
    let v = exact_volumes(&s);
    assert!((v[0] - 324.0).abs() < 1e-3, "{v:?}");
}

/// The same for a region saved with a curve in hundreds of pieces (#4126, where a design of 0.18.1
/// had saved 786 for the wall of a shell and the wall now has 787): the order of the curves names
/// the region however long the list is.
#[test]
fn a_span_pick_of_many_hundred_pieces_still_names_its_region() {
    // By the integral of 4 - x², 9 mm² left of the wall and 5/3 mm² right of it.
    for (point, area) in [([-1.0, 3.0], 9.0), ([1.3, 3.0], 5.0 / 3.0)] {
        let mut s = parabola_chord_and_wall();
        run(&mut s, "solid.extrude", json!({"sketch": "Bowl", "profiles": [{"point": point}], "distance": 3}));
        let mut saved = saved_loop(&s);
        let at = saved.iter().position(|id| id == "n1").expect("the conic is on both sides");
        saved.splice(at..at, vec!["n1".to_string(); 700]);
        let id = s.doc.features.last().unwrap().id;
        if let Some(f) = s.doc_mut().feature_mut(id)
            && let FeatureKind::Extrude { profiles, .. } = &mut f.kind
        {
            *profiles = ProfileSel::Curves { loops: vec![saved], sides: Vec::new(), holes: Vec::new(), beside: Vec::new() };
        }
        s.refresh();
        assert_eq!(last_error(&s), None, "the side with {point:?}");
        let v = exact_volumes(&s);
        assert!(v.len() == 1 && (v[0] - 3.0 * area).abs() < 1e-3, "{v:?} for {area} mm² by 3 mm");
    }
}

/// Of two regions bounded by the same curves, the one picked is cut by a new line: the other is
/// now the one region those curves bound, and it is not taken for the one picked. The pick was
/// saved span by span, and no region has those spans now: an error, not the other region.
#[test]
fn a_span_pick_is_not_taken_for_its_twin_when_a_line_cuts_it() {
    let mut s = parabola_chord_and_wall();
    // Right of the wall: the integral of 4 - x² from 1 to 2 is 5/3.
    run(&mut s, "solid.extrude", json!({"sketch": "Bowl", "profiles": [{"point": [1.5, 3]}], "distance": 3}));
    let v = exact_volumes(&s);
    assert!((v[0] - 5.0).abs() < 1e-3, "{v:?}");
    let saved = saved_loop(&s);
    assert!(saved.iter().filter(|id| *id == "n1").count() > 1, "saved span by span: {saved:?}");
    run(&mut s, "sketch.edit", json!({"sketch": "Bowl"}));
    run(&mut s, "sketch.line", json!({"points": [[1.6, 2], [1.6, 4]], "ids": ["cut"]}));
    run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": "cut", "mode": "vertical"}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "cut.start", "b": "n1"}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "cut.end", "b": "chord"}));
    run(&mut s, "sketch.finish", json!({}));
    let error = last_error(&s).unwrap_or_else(|| panic!("the left region was taken: {:?}", exact_volumes(&s)));
    assert!(error.contains("no profile of Bowl is bounded by exactly"), "{error}");
}

/// New explicit API lists are sets even when reordered or repeated. Their saved
/// form must not accidentally become a legacy graph-span multiset.
#[test]
fn explicit_curve_pick_normalizes_repeats_before_save_and_parameter_edit() {
    let mut s = tray();
    run(&mut s, "solid.extrude", json!({"sketch":"Tray","profiles":[{"curves":["top","bottom","div","left","bottom","top"]}],"distance":10}));
    let ProfileSel::Curves { loops, .. } = extrude_kind(&s) else { panic!("{:?}", extrude_kind(&s)) };
    assert_eq!(loops, vec![vec!["top", "bottom", "div", "left"]]);
    let mut reopened = crate::session_new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
    run(&mut reopened, "parameters.change", json!({"name":"split","expression":"20 mm"}));
    assert_eq!(last_error(&reopened), None);
    assert!((volumes(&reopened)[0] - 4000.0).abs() < 1.0);
}

#[test]
fn repeated_explicit_curve_ids_do_not_count_split_graph_spans() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"S"}));
    run(&mut s, "sketch.line", json!({"points":[[0,0],[10,0],[10,10],[0,10]],"closed":true,"ids":["a","b","c","d"]}));
    run(&mut s, "sketch.line", json!({"points":[[5,-5],[5,0]],"ids":["stub"]}));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(s.model.state().sketches[0].profiles[0].outer_curves.iter().filter(|id| *id == "a").count(), 2);
    run(&mut s, "solid.extrude", json!({"sketch":"S","profiles":[{"curves":["d","a","a","a","c","b"]}],"distance":2}));
    let ProfileSel::Curves { loops, .. } = extrude_kind(&s) else { panic!("{:?}", extrude_kind(&s)) };
    assert_eq!(loops, vec![vec!["d", "a", "c", "b"]]);
    let reopened = crate::session_new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
    assert_eq!(last_error(&reopened), None);
    assert!((volumes(&reopened)[0] - 200.0).abs() < 1e-3);
}

/// Curves cut into several pieces of one loop still name it: a line ending on the square's
/// bottom from outside cuts the bottom in two, both pieces on the square's loop.
#[test]
fn a_curve_cut_into_pieces_still_names_its_profile() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0], [10, 10], [0, 10]], "closed": true, "ids": ["a", "b", "c", "d"]}));
    run(&mut s, "sketch.line", json!({"points": [[5, -5], [5, 0]], "ids": ["stub"]}));
    run(&mut s, "sketch.finish", json!({}));
    let ps = &s.model.state().sketches[0].profiles;
    assert_eq!(ps.len(), 1);
    assert_eq!(ps[0].outer_curves.iter().filter(|c| *c == "a").count(), 2, "the bottom is in two pieces: {:?}", ps[0].outer_curves);
    run(&mut s, "solid.extrude", json!({"sketch": "S", "profiles": [{"curves": ["a", "b", "c", "d"]}], "distance": 2}));
    assert_eq!(last_error(&s), None);
    assert!((volumes(&s)[0] - 200.0).abs() < 1e-3, "{:?}", volumes(&s));
}

/// Both halves of a circle cut by a line are bounded by the same two curves: an error, not one
/// of them. A list no profile matches is an error too.
#[test]
fn ambiguous_and_missing_curve_picks_are_errors() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10, "id": "ring"}));
    run(&mut s, "sketch.line", json!({"points": [[-20, 0], [20, 0]], "ids": ["cut"]}));
    run(&mut s, "sketch.circle.center", json!({"center": [40, 0], "radius": 3, "id": "dot"}));
    run(&mut s, "sketch.finish", json!({}));
    let e = s.execute("solid.extrude", &json!({"sketch": "S", "profiles": [{"curves": ["ring", "cut"]}], "distance": 2})).unwrap_err().to_string();
    assert!(e.contains("2 profiles"), "{e}");
    assert!(s.model.state().bodies.is_empty());
    let e = s.execute("solid.extrude", &json!({"sketch": "S", "profiles": [{"curves": ["ring"]}], "distance": 2})).unwrap_err().to_string();
    assert!(e.contains("no profile"), "{e}");
    let e = s.execute("solid.extrude", &json!({"sketch": "S", "profiles": [{"curves": ["dot", "cut"]}], "distance": 2})).unwrap_err().to_string();
    assert!(e.contains("no profile"), "{e}");
    // A closed curve alone.
    run(&mut s, "solid.extrude", json!({"sketch": "S", "profiles": [{"curves": ["dot"]}], "distance": 2}));
    assert!((volumes(&s)[0] - std::f64::consts::PI * 9.0 * 2.0).abs() < 0.5, "{:?}", volumes(&s));
}

/// An island inside the picked outline is its hole, as with a pick by point; the island is a
/// profile of its own, picked by its curve.
#[test]
fn a_curve_pick_keeps_islands_as_holes() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0], [20, 20], [0, 20]], "closed": true, "ids": ["a", "b", "c", "d"]}));
    run(&mut s, "sketch.circle.center", json!({"center": [10, 10], "radius": 5, "id": "hole"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "profiles": [{"curves": ["a", "b", "c", "d"]}], "distance": 1}));
    let disc = std::f64::consts::PI * 25.0;
    assert!((volumes(&s)[0] - (400.0 - disc)).abs() < 0.5, "{:?}", volumes(&s));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "profiles": [{"curves": ["hole"]}], "distance": 1, "operation": "new"}));
    assert!((volumes(&s)[1] - disc).abs() < 0.5, "{:?}", volumes(&s));
}

/// Curve picks are saved in the design file and read back; timeline.edit takes the command's
/// `profiles` form.
#[test]
fn curve_picks_save_load_and_edit() {
    let mut s = tray();
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "Tray", "profiles": [{"curves": ["left", "bottom", "div", "top"]}], "distance": 10, "name": "Bay"}),
    );
    let text = serde_json::to_string(&*s.doc).unwrap();
    let doc = solidcraft_doc::format::read(&text).unwrap();
    let mut t = crate::session_new(doc);
    assert_eq!(extrude_kind(&t), extrude_kind(&s));
    run(&mut t, "parameters.change", json!({"name": "split", "expression": "20 mm"}));
    assert!((volumes(&t)[0] - 4000.0).abs() < 1.0, "{:?}", volumes(&t));
    // Switch to the right bay through timeline.edit.
    run(&mut t, "timeline.edit", json!({"feature": "Bay", "set": {"profiles": [{"curves": ["div", "bottom", "right", "top"]}]}}));
    assert!((volumes(&t)[0] - 8000.0).abs() < 1.0, "{:?}", volumes(&t));
    run(&mut t, "timeline.edit", json!({"feature": "Bay", "set": {"profiles": [{"point": [5, 5]}]}}));
    assert!(matches!(extrude_kind(&t), ProfileSel::Curves { .. }), "{:?}", extrude_kind(&t));
    assert!((volumes(&t)[0] - 4000.0).abs() < 1.0, "{:?}", volumes(&t));
    // An old design's point pick still loads and evaluates.
    let saved = serde_json::to_string(&extrude_kind(&s)).unwrap();
    let old = text.replace(&saved, r#"{"type":"points","points":[[25.0,10.0]]}"#);
    assert_ne!(old, text);
    let t = crate::session_new(solidcraft_doc::format::read(&old).unwrap());
    assert!((volumes(&t)[0] - 6000.0).abs() < 1.0, "{:?}", volumes(&t));
}

/// Two separate 10 x 10 squares, the first at x 0..10 and the second at x 20..30, each named by
/// its four lines.
fn two_squares() -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Pair"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0], [10, 10], [0, 10]], "closed": true, "ids": ["a1", "a2", "a3", "a4"]}));
    run(&mut s, "sketch.line", json!({"points": [[20, 0], [30, 0], [30, 10], [20, 10]], "closed": true, "ids": ["b1", "b2", "b3", "b4"]}));
    run(&mut s, "sketch.finish", json!({}));
    s
}

/// A `profiles` list that mixes `{curves}` and `{point}` picks is one extrude of every region
/// picked, the same as the all-curves list.
#[test]
fn a_profiles_list_can_mix_curve_and_point_picks() {
    let mut s = two_squares();
    run(&mut s, "solid.extrude", json!({"sketch": "Pair", "profiles": [{"curves": ["a1", "a2", "a3", "a4"]}, {"point": [25, 5]}], "distance": 5}));
    assert_eq!(last_error(&s), None);
    let mixed = volumes(&s);
    // The squares do not touch, so each is a body of its own: 2 x 10 x 10 x 5 mm^3 in all.
    assert_eq!(mixed.len(), 2, "{mixed:?}");
    assert!((mixed.iter().sum::<f64>() - 1000.0).abs() < 1e-3, "{mixed:?}");
    // Each entry is saved as that entry is saved alone in a list.
    let ProfileSel::Mixed { picks } = extrude_kind(&s) else { panic!("{:?}", extrude_kind(&s)) };
    assert!(matches!(picks.as_slice(), [ProfileSel::Curves { loops: a, .. }, ProfileSel::Curves { loops: b, .. }] if a.len() == 1 && b.len() == 1));

    let mut t = two_squares();
    run(
        &mut t,
        "solid.extrude",
        json!({"sketch": "Pair", "profiles": [{"curves": ["a1", "a2", "a3", "a4"]}, {"curves": ["b1", "b2", "b3", "b4"]}], "distance": 5}),
    );
    assert_eq!(volumes(&t).len(), mixed.len());
    assert!((volumes(&t).iter().sum::<f64>() - 1000.0).abs() < 1e-3, "{:?}", volumes(&t));
}

/// `profiles` as timeline.inspect shows it, copied without its `type` (`{"loops": [...], "sides":
/// [...]}`), goes back through timeline.edit as the stored form does; so do new loops of curve
/// ids, or of curves with their sides, in that form. Anything else is still refused, naming the
/// stored form.
#[test]
fn timeline_edit_takes_the_stored_curve_pick_without_its_type() {
    let total = |s: &Session| volumes(s).iter().sum::<f64>();
    let mut s = two_squares();
    run(&mut s, "solid.extrude", json!({"sketch": "Pair", "profiles": [{"curves": ["a1", "a2", "a3", "a4"]}], "distance": 5, "name": "Pad"}));
    let picked = extrude_kind(&s);
    assert!((total(&s) - 500.0).abs() < 1e-3, "{:?}", volumes(&s));
    let stored = run(&mut s, "timeline.inspect", json!({"feature": "Pad"}))["definition"]["profiles"].clone();
    assert_eq!(stored["type"], "curves", "{stored}");
    let mut copied = stored.clone();
    copied.as_object_mut().unwrap().remove("type");

    // The value read, sent back as it is: the same pick and the same body.
    run(&mut s, "timeline.edit", json!({"feature": "Pad", "set": {"profiles": copied}}));
    assert_eq!(extrude_kind(&s), picked);
    assert_eq!(last_error(&s), None);
    assert!((total(&s) - 500.0).abs() < 1e-3, "{:?}", volumes(&s));

    // New loops in that form: both squares.
    run(&mut s, "timeline.edit", json!({"feature": "Pad", "set": {"profiles": {"loops": [["a1", "a2", "a3", "a4"], ["b1", "b2", "b3", "b4"]]}}}));
    assert!(matches!(extrude_kind(&s), ProfileSel::Curves { loops, .. } if loops.len() == 2), "{:?}", extrude_kind(&s));
    assert!((total(&s) - 1000.0).abs() < 1e-3, "{:?}", volumes(&s));

    // Loops of curves with their sides: the second square alone (drawn anticlockwise, so it lies
    // left of each of its lines).
    let sided: Vec<Value> = ["b1", "b2", "b3", "b4"].iter().map(|c| json!({"curve": c, "side": "left"})).collect();
    run(&mut s, "timeline.edit", json!({"feature": "Pad", "set": {"profiles": {"loops": [sided]}}}));
    assert!(matches!(extrude_kind(&s), ProfileSel::SidedCurves { .. }), "{:?}", extrude_kind(&s));
    assert_eq!(last_error(&s), None);
    assert!((total(&s) - 500.0).abs() < 1e-3, "{:?}", volumes(&s));

    // The stored form with its `type` still passes.
    run(&mut s, "timeline.edit", json!({"feature": "Pad", "set": {"profiles": stored}}));
    assert_eq!(extrude_kind(&s), picked);
    assert!((total(&s) - 500.0).abs() < 1e-3, "{:?}", volumes(&s));

    // An object of another shape is refused as before, and the message gives the stored form.
    for profiles in [
        json!({"loops": [["a1", "a2", "a3", "a4"]], "curves": ["a1"]}),
        json!({"loops": ["a1", "a2"]}),
        json!({}),
        json!({"loops": [[{}]]}),
        json!({"loops": [[{"curve": "a1"}]]}),
        json!({"loops": [["a1", "a2", "a3", "a4"]], "sides": 5}),
    ] {
        let e = s.execute("timeline.edit", &json!({"feature": "Pad", "set": {"profiles": profiles}})).unwrap_err().to_string();
        assert!(e.contains(r#"curve-id picks such as `[{"curves": ["c1"]}]`"#), "{profiles}: {e}");
        assert!(e.contains(r#"`{"type": "curves", "loops": [["c1"]]}`"#), "{profiles}: {e}");
    }
    assert_eq!(extrude_kind(&s), picked);
}

/// An index may sit beside a point pick too; the points of the list can come first.
#[test]
fn a_profiles_list_can_mix_an_index_with_curves_and_points() {
    let mut s = two_squares();
    run(&mut s, "solid.extrude", json!({"sketch": "Pair", "profiles": [{"point": [5, 5]}, ["b1", "b2", "b3", "b4"]], "distance": 5}));
    assert!((volumes(&s).iter().sum::<f64>() - 1000.0).abs() < 1e-3, "{:?}", volumes(&s));
    let mut s = two_squares();
    let first = solidcraft_doc::profile_selection_indices(
        s.model.state().sketch(s.doc.features.last().map(|f| f.id).unwrap_or(0)).unwrap(),
        &ProfileSel::Curves {
            loops: vec![vec!["a1".into(), "a2".into(), "a3".into(), "a4".into()]],
            sides: Vec::new(),
            holes: Vec::new(),
            beside: Vec::new(),
        },
    )
    .unwrap()[0];
    run(&mut s, "solid.extrude", json!({"sketch": "Pair", "profiles": [first, {"point": [25, 5]}], "distance": 5}));
    assert!((volumes(&s).iter().sum::<f64>() - 1000.0).abs() < 1e-3, "{:?}", volumes(&s));
}

/// A point in no region is refused with an error, also beside curve picks.
#[test]
fn a_mixed_profiles_list_with_a_point_outside_every_region_is_refused() {
    let mut s = two_squares();
    let err = s
        .execute("solid.extrude", &json!({"sketch": "Pair", "profiles": [{"curves": ["a1", "a2", "a3", "a4"]}, {"point": [15, 5]}], "distance": 5}))
        .unwrap_err();
    assert!(err.to_string().contains("contains the point"), "{err}");
    assert!(volumes(&s).is_empty());
}

/// A mixed list builds what the list of the same regions in one form builds, and each of its
/// entries is saved as that entry is saved alone in a list of its form, but for the outlines beside
/// it: the other square is beside an entry alone, and picked too in the mixed list (#41528).
#[test]
fn a_mixed_profiles_list_is_saved_as_the_list_of_one_form() {
    let alone = |profiles: Value| {
        let mut s = two_squares();
        run(&mut s, "solid.extrude", json!({"sketch": "Pair", "profiles": profiles, "distance": 5}));
        let mut kind = extrude_kind(&s);
        let ProfileSel::Curves { beside, .. } = &mut kind else { panic!("{kind:?}") };
        assert_eq!(std::mem::take(beside).len(), 1);
        kind
    };
    let mut t = two_squares();
    run(&mut t, "solid.extrude", json!({"sketch": "Pair", "profiles": [["b4", "b1", "b2", "b3"], {"point": [5, 5]}], "distance": 5}));
    let expected = ProfileSel::Mixed { picks: vec![alone(json!([["b4", "b1", "b2", "b3"]])), alone(json!([{"point": [5, 5]}]))] };
    assert_eq!(extrude_kind(&t), expected);
    let mut s = two_squares();
    run(&mut s, "solid.extrude", json!({"sketch": "Pair", "profiles": [{"point": [25, 5]}, {"point": [5, 5]}], "distance": 5}));
    assert!((volumes(&s).iter().sum::<f64>() - volumes(&t).iter().sum::<f64>()).abs() < 1e-3);
}

/// One region picked twice, once by its curves and once by a point, is refused, as a list of
/// indices or of points refuses a repeat; so is a curve pick that bounds no profile.
#[test]
fn a_mixed_profiles_list_that_names_a_region_twice_is_refused() {
    let mut s = two_squares();
    let err = s
        .execute("solid.extrude", &json!({"sketch": "Pair", "profiles": [{"curves": ["a1", "a2", "a3", "a4"]}, {"point": [5, 5]}], "distance": 5}))
        .unwrap_err();
    assert!(err.to_string().contains("same profile"), "{err}");
    let err =
        s.execute("solid.extrude", &json!({"sketch": "Pair", "profiles": [{"curves": ["a1", "b2"]}, {"point": [5, 5]}], "distance": 5})).unwrap_err();
    assert!(err.to_string().contains("no profile of Pair is bounded by exactly the curves"), "{err}");
    let err =
        s.execute("solid.extrude", &json!({"sketch": "Pair", "profiles": [{"curves": ["a1", "a2", "a3", "a4"]}, 99], "distance": 5})).unwrap_err();
    assert!(err.to_string().contains("no profile 99"), "{err}");
    assert!(volumes(&s).is_empty());
}

/// The other commands that take `profiles` with a sketch read a mixed list too (a surface
/// extrude here), and so does a redefine of the feature.
#[test]
fn a_mixed_profiles_list_works_for_surfaces_and_in_a_redefine() {
    let mut s = two_squares();
    run(&mut s, "surface.extrude", json!({"sketch": "Pair", "profiles": [{"curves": ["a1", "a2", "a3", "a4"]}, {"point": [25, 5]}], "distance": 5}));
    assert!(s.doc.features.last().is_some_and(|f| s.model.result(f.id).is_some_and(|r| r.error.is_none())));

    let mut t = two_squares();
    run(&mut t, "solid.extrude", json!({"sketch": "Pair", "profiles": [{"point": [5, 5]}], "distance": 5, "name": "Bay"}));
    assert!((volumes(&t).iter().sum::<f64>() - 500.0).abs() < 1e-3, "{:?}", volumes(&t));
    run(&mut t, "timeline.edit", json!({"feature": "Bay", "set": {"profiles": [{"curves": ["a1", "a2", "a3", "a4"]}, {"point": [25, 5]}]}}));
    assert_eq!(last_error(&t), None);
    assert!((volumes(&t).iter().sum::<f64>() - 1000.0).abs() < 1e-3, "{:?}", volumes(&t));
}

/// A malformed point inside a mixed list gets the error a list of points gives.
#[test]
fn a_mixed_profiles_list_with_a_malformed_point_says_so() {
    let mut s = two_squares();
    for profiles in [json!([0, {"point": "x"}]), json!([0, {"point": [1]}]), json!([{"curves": ["a1", "a2", "a3", "a4"]}, {"point": [1, "y"]}])] {
        let err = s.execute("solid.extrude", &json!({"sketch": "Pair", "profiles": profiles, "distance": 5})).unwrap_err();
        assert!(err.to_string().contains("profile point must be [x, y]"), "{profiles}: {err}");
    }
    let err = s.execute("solid.extrude", &json!({"sketch": "Pair", "profiles": [{"point": "x"}, {"point": [1, 2]}], "distance": 5})).unwrap_err();
    assert!(err.to_string().contains("profile point must be [x, y]"), "{err}");
    assert!(volumes(&s).is_empty());
}

/// Two circles of radius `r` 0.6 mm apart and a fixed line through both centres, drawn on from
/// below and ending just above the lower circle: on r = 3.04 mm the line cuts the lens and the
/// lower crescent into mirror twins, which the curves around them can't tell apart.
fn twin_sketch(r: &str) -> Session {
    let mut s = Session::default();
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
    // A region bounded by an ellipse, which no side of a curve can name: a pick list with it is
    // not saved by sides.
    run(&mut s, "sketch.ellipse", json!({"center": [30, 10], "major": [34, 10], "minor_radius": 3}));
    run(&mut s, "sketch.finish", json!({}));
    s
}

/// The region inside the ellipse of [`twin_sketch`].
const ELLIPSE_PICK: [f64; 2] = [30.0, 10.0];

/// Halves of the lens (the first two) and of the lower crescent (the last two) of [`twin_sketch`].
const TWIN_PICKS: [[f64; 2]; 4] = [[-1.26, 19.7], [1.26, 19.7], [-0.5, 16.5], [0.5, 16.5]];

/// Mirror twins picked by a mixed list (an index beside points) are still the regions under
/// those picks after a parameter change renumbers the regions: the points are kept as a list of
/// points keeps them (#22390, by the sides of their curves since #35324), not turned into region
/// numbers that name other regions.
#[test]
fn twin_regions_picked_by_a_mixed_list_follow_a_change_of_the_regions() {
    let mixed = |r: &str| {
        let mut s = twin_sketch(r);
        let id = s.doc.find_feature("s").unwrap().id;
        let first = {
            let st = s.model.state();
            let profiles = &st.sketch(id).unwrap().profiles;
            solidcraft_sketch::profile_at_point(profiles, solidcraft_kernel::api::record::Vec2::new(TWIN_PICKS[0][0], TWIN_PICKS[0][1])).unwrap()
        };
        let profiles = json!([first, {"point": TWIN_PICKS[1]}, {"point": TWIN_PICKS[2]}, {"point": TWIN_PICKS[3]}, {"point": ELLIPSE_PICK}]);
        run(&mut s, "solid.extrude", json!({"sketch": "s", "profiles": profiles, "distance": 2, "name": "E"}));
        s
    };
    let by_points = |r: &str, picks: &[[f64; 2]]| {
        let mut s = twin_sketch(r);
        let mut profiles: Vec<Value> = picks.iter().map(|p| json!({"point": p})).collect();
        profiles.push(json!({"point": ELLIPSE_PICK}));
        run(&mut s, "solid.extrude", json!({"sketch": "s", "profiles": profiles, "distance": 2, "name": "E"}));
        s
    };
    let total = |s: &Session| volumes(s).iter().sum::<f64>();
    let mut s = mixed("3.04 mm");
    assert_eq!(last_error(&s), None);
    let ProfileSel::Mixed { picks } = extrude_kind(&s) else { panic!("{:?}", extrude_kind(&s)) };
    assert_eq!(picks.len(), 5);
    // Each point is kept as it is alone in a list, by the sides of the curves its twin region lies
    // on (#35324); the ellipse's region is saved by its boundary.
    assert!(matches!(&picks[1..4], [ProfileSel::SidedCurves { .. }, ProfileSel::SidedCurves { .. }, ProfileSel::SidedCurves { .. }]), "{picks:?}");
    assert!(matches!(&picks[4], ProfileSel::WholeBoundaries { .. }), "{picks:?}");
    assert_eq!(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap(), *s.doc, "the saved picks reopen");
    assert!((total(&s) - total(&by_points("3.04 mm", &TWIN_PICKS))).abs() < 1e-3);
    // The radius grows until the line no longer cuts the lens: the regions are renumbered.
    run(&mut s, "parameters.change", json!({"name": "r", "expression": "3.45 mm"}));
    assert_eq!(last_error(&s), None);
    let built = total(&by_points("3.45 mm", &TWIN_PICKS[1..]));
    assert!((total(&s) - built).abs() < 1e-3, "{} after the change, {built} built so", total(&s));
}

/// A drawn rectangle `r1`..`r4` that crosses the outline of the box it is drawn on is cut in two
/// by that outline (projected reference geometry), and a square `q1`..`q4` stands apart.
fn cut_outline() -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S1"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "10 mm", "name": "E1"}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [10, 10, 10]}, "name": "S2"}));
    run(&mut s, "sketch.line", json!({"points": [[30, 5], [50, 5], [50, 15], [30, 15]], "closed": true, "ids": ["r1", "r2", "r3", "r4"]}));
    run(&mut s, "sketch.line", json!({"points": [[60, 0], [70, 0], [70, 10], [60, 10]], "closed": true, "ids": ["q1", "q2", "q3", "q4"]}));
    run(&mut s, "sketch.finish", json!({}));
    s
}

/// A curve entry of a mixed list names the one region its curves bound, as a curve-only list does:
/// it is not grown to the whole drawn rectangle that the outline of the box cuts in two.
#[test]
fn a_curve_pick_in_a_mixed_list_is_not_grown_to_the_drawn_profile() {
    let piece = ["l4", "r3", "r4", "r1"];
    let volume_of = |profiles: Value| {
        let mut s = cut_outline();
        run(&mut s, "solid.extrude", json!({"sketch": "S2", "profiles": profiles, "distance": 5, "operation": "new"}));
        volumes(&s).iter().sum::<f64>() - 40.0 * 20.0 * 10.0
    };
    // The piece inside the box is 10 x 10 mm; the other piece (outside the box) is another 100 mm².
    assert!((volume_of(json!([{"curves": piece}])) - 100.0 * 5.0).abs() < 1e-3);
    let mixed = volume_of(json!([{"curves": piece}, {"point": [65, 5]}]));
    assert!((mixed - 200.0 * 5.0).abs() < 1e-3, "{mixed}");
}

/// A 40 × 30 block with a 20 × 20 notch, its six lines dimensioned to dof 0, the notch wall `l4`
/// driven by the parameter `D` (20 mm), extruded 10 mm with every profile.
fn notched_block() -> Session {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "D", "expression": "20 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Profile"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0], [40, 30], [20, 30], [20, 10], [0, 10]], "closed": true, "infer": true}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": "40 mm"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": "30 mm"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l3"], "value": "20 mm"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l4"], "value": "D"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10, "name": "Block"}));
    s
}

/// A parameter that runs the notch wall past the bottom line makes the one loop cross itself, so
/// it bounds two regions and the extrude of every profile makes two bodies. That stays as it was;
/// the extrude now says why (#29849), and says nothing again once the loop is simple.
#[test]
fn an_extrude_of_every_profile_says_when_its_loop_comes_to_cross_itself() {
    let mut s = notched_block();
    let block = s.doc.features.last().map(|f| f.id).unwrap_or_default();
    let warning = |s: &Session| s.model.result(block).and_then(|r| r.warning.clone());
    assert_eq!(volumes(&s).len(), 1);
    assert_eq!(warning(&s), None);
    let reply = run(&mut s, "parameters.change", json!({"name": "D", "expression": "35 mm"}));
    assert_eq!(reply["errors"], json!([]), "{reply}");
    assert_eq!(volumes(&s).len(), 2, "every profile is still taken");
    assert_eq!(
        warning(&s).as_deref(),
        Some("the outline of `Profile` crosses itself (`l1` and `l4` cross), so it bounds 2 regions and `Block` extrudes each of them")
    );
    run(&mut s, "parameters.change", json!({"name": "D", "expression": "20 mm"}));
    assert_eq!(volumes(&s).len(), 1);
    assert_eq!(warning(&s), None);
}

/// The note of `notched_block`'s extrude while `D` runs the notch wall `l4` past the bottom line.
const BLOCK_CROSSES: &str = "the outline of `Profile` crosses itself (`l1` and `l4` cross), so it bounds 2 regions and `Block` extrudes each of them";

/// `parameters.change` setting one parameter: by `name`, or (`many`) in `changes`.
fn change(s: &mut Session, many: bool, name: &str, expression: &str) -> Value {
    let p = if many { json!({"changes": {name: expression}}) } else { json!({"name": name, "expression": expression}) };
    run(s, "parameters.change", p)
}

/// The warning of the design's last feature (the extrude) on the timeline.
fn block_warning(s: &Session) -> Option<String> {
    let block = s.doc.features.last().map(|f| f.id).unwrap_or_default();
    s.model.result(block).and_then(|r| r.warning.clone())
}

/// `notched_block`'s outline and a second one like it beside it, whose notch wall `l10` is driven
/// by `E` (20 mm), in one sketch, extruded 10 mm with every profile.
fn two_notched_blocks() -> Session {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "D", "expression": "20 mm"}));
    run(&mut s, "parameters.add", json!({"name": "E", "expression": "20 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Profile"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0], [40, 30], [20, 30], [20, 10], [0, 10]], "closed": true, "infer": true}));
    run(&mut s, "sketch.line", json!({"points": [[100, 50], [140, 50], [140, 80], [120, 80], [120, 60], [100, 60]], "closed": true, "infer": true}));
    for (line, value) in
        [("l1", "40 mm"), ("l2", "30 mm"), ("l3", "20 mm"), ("l4", "D"), ("l7", "40 mm"), ("l8", "30 mm"), ("l9", "20 mm"), ("l10", "E")]
    {
        run(&mut s, "sketch.dimension", json!({"entities": [line], "value": value}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10, "name": "Block"}));
    s
}

/// The `parameters.change` reply says when the change gives a feature a warning (#29849): a
/// parameter that makes the loop cross itself lists the extrude and its note in `warnings`, by
/// name and in `changes`.
#[test]
fn a_parameter_change_that_makes_a_loop_cross_itself_says_so_in_its_reply() {
    for many in [false, true] {
        let mut s = notched_block();
        let reply = change(&mut s, many, "D", "35 mm");
        assert_eq!(block_warning(&s).as_deref(), Some(BLOCK_CROSSES), "many: {many}");
        assert_eq!(reply["errors"], json!([]), "{reply}");
        assert_eq!(reply["warnings"], json!([{"feature": "Block", "warning": BLOCK_CROSSES}]), "{reply}");
    }
}

/// A change that keeps the crossing but changes the note (a second outline comes to cross as well)
/// lists the feature with its warning as it is now.
#[test]
fn a_parameter_change_that_changes_a_warning_gives_the_new_one_in_its_reply() {
    let second = "the outline of `Profile` crosses itself (`l7` and `l10` cross), so it bounds 2 regions and `Block` extrudes each of them";
    let both = format!("{BLOCK_CROSSES}; {second}");
    for many in [false, true] {
        let mut s = two_notched_blocks();
        assert_eq!((volumes(&s).len(), block_warning(&s)), (2, None), "many: {many}");
        change(&mut s, many, "D", "35 mm");
        assert_eq!(block_warning(&s).as_deref(), Some(BLOCK_CROSSES), "many: {many}");
        let reply = change(&mut s, many, "E", "35 mm");
        assert_eq!(volumes(&s).len(), 4, "every profile is still taken: {reply}");
        assert_eq!(block_warning(&s).as_deref(), Some(both.as_str()), "many: {many}");
        assert_eq!(reply["warnings"], json!([{"feature": "Block", "warning": both}]), "{reply}");
    }
}

/// A change that leaves every warning as it was lists none: no warning before or after, or the
/// same note before and after (the wall runs further past the bottom line).
#[test]
fn a_parameter_change_that_leaves_the_warnings_as_they_were_lists_none() {
    for many in [false, true] {
        let mut s = notched_block();
        let reply = change(&mut s, many, "D", "25 mm");
        assert_eq!(block_warning(&s), None, "many: {many}");
        assert!(reply.get("warnings").is_none(), "{reply}");
        change(&mut s, many, "D", "35 mm");
        let reply = change(&mut s, many, "D", "40 mm");
        assert_eq!(block_warning(&s).as_deref(), Some(BLOCK_CROSSES), "many: {many}");
        assert!(reply.get("warnings").is_none(), "{reply}");
    }
}

/// A change that ends a warning lists the feature with `warning: null`, so a caller that read the
/// note in an earlier reply learns that it no longer holds.
#[test]
fn a_parameter_change_that_ends_a_warning_lists_it_as_null() {
    for many in [false, true] {
        let mut s = notched_block();
        change(&mut s, many, "D", "35 mm");
        let reply = change(&mut s, many, "D", "20 mm");
        assert_eq!((volumes(&s).len(), block_warning(&s)), (1, None), "many: {many}");
        assert_eq!(reply["warnings"], json!([{"feature": "Block", "warning": null}]), "{reply}");
    }
}

/// A loop that only touches itself says nothing: one whose corner lies on another of its sides,
/// and a bow tie whose two middle corners are at one point. Each bounds two regions where they
/// touch, but no two of its curves cross.
#[test]
fn an_extrude_of_every_profile_is_quiet_about_a_loop_that_only_touches_itself() {
    let corner_on_a_side = json!([[0, 0], [40, 0], [40, 20], [20, 0], [0, 20]]);
    let bow_tie = json!([[0, 0], [20, 10], [40, 0], [40, 20], [20, 10], [0, 20]]);
    for points in [corner_on_a_side, bow_tie] {
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Touching"}));
        run(&mut s, "sketch.line", json!({"points": points, "closed": true, "infer": false}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 5, "name": "Pieces"}));
        let id = s.doc.features.last().map(|f| f.id).unwrap_or_default();
        assert_eq!(last_error(&s), None, "{points}");
        assert!(!volumes(&s).is_empty(), "{points}");
        assert_eq!(s.model.result(id).and_then(|r| r.warning.clone()), None, "{points}");
    }
}

/// Refs #12767: the corner region of a rectangle bounded by a conic must extrude.
/// At rho=1/2 the conic is the quadratic Bezier (10,0), (20,0), (20,10).
/// Its area against the two rectangle sides is 10*10/6 mm²; height 10 gives 500/3 mm³.
#[test]
fn a_rectangle_corner_bounded_by_a_parabolic_conic_extrudes() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0], [20, 20], [0, 20]], "closed": true}));
    run(&mut s, "sketch.conic", json!({"start": [10, 0], "end": [20, 10], "apex": [20, 0], "rho": 0.5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": 1, "profiles": [1], "exact_regions": true, "distance": "10 mm", "operation": "new"}));
    assert_eq!(last_error(&s), None);
    let bodies = &s.model.state().bodies;
    assert_eq!(bodies.len(), 1);
    assert!(bodies[0].body.validity().is_empty(), "{:?}", bodies[0].body.validity());
    let measured = solidcraft_kernel::measure(&bodies[0].body).unwrap();
    assert!((measured.volume - 500.0 / 3.0).abs() < 1e-6, "{}", measured.volume);
}

/// A simple closed outline of 1000 lines, extruded with every profile, gives one body and no note
/// about a crossing, within a loose time bound: in the `ci` profile the extrude takes about 1 s
/// (1.7 s when every pair of its lines was searched for a crossing), and the bound is ten times
/// that, so a slower machine passes it.
#[test]
fn an_extrude_of_every_profile_of_a_large_simple_outline_is_quiet() {
    let n = 1000;
    let points: Vec<Value> = (0..n)
        .map(|i| {
            let t = std::f64::consts::TAU * f64::from(i) / f64::from(n);
            json!([100.0 * t.det_cos(), 100.0 * t.det_sin()])
        })
        .collect();
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
    run(&mut s, "sketch.line", json!({"points": points, "closed": true, "infer": false}));
    run(&mut s, "sketch.finish", json!({}));
    let started = std::time::Instant::now();
    run(&mut s, "solid.extrude", json!({"distance": 5, "name": "Plate"}));
    let elapsed = started.elapsed();
    let id = s.doc.features.last().map(|f| f.id).unwrap_or_default();
    assert_eq!(last_error(&s), None);
    assert_eq!(volumes(&s).len(), 1);
    assert_eq!(s.model.result(id).and_then(|r| r.warning.clone()), None);
    assert!(elapsed < std::time::Duration::from_secs(10), "extrude of every profile of a {n}-line outline took {elapsed:?}");
}

/// The volume and face count of every body, smallest first.
fn measured(s: &mut Session) -> Vec<(f64, u64)> {
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().expect("bodies");
    let mut all: Vec<(f64, u64)> = bodies.iter().map(|b| (b["volume_mm3"].as_f64().unwrap(), b["faces"].as_u64().unwrap())).collect();
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    all
}

fn same_bodies(what: &str, got: &[(f64, u64)], want: &[(f64, u64)]) {
    let same = got.len() == want.len() && got.iter().zip(want).all(|(g, w)| (g.0 - w.0).abs() < 1e-3 && g.1 == w.1);
    assert!(same, "{what}: {got:?}, wanted {want:?}");
}

/// The regions of the spline (0, 0), (80, 40), (-50, 40), (30, 0) and the line that closes it, 10 mm
/// thick: under the crossing (five faces) and the loop above it (four). From the curve's integral.
const UNDER_THE_CROSSING: (f64, u64) = (1222.089663, 5);
const LOOP_ABOVE_IT: (f64, u64) = (3622.089663, 4);

/// #41751: extruding a sketch whose spline crosses itself makes both of its regions, and each is
/// picked by a point in it, by its curves or by its place in the list, the larger first. The one
/// under the crossing was not there, and the loop had 341 faces.
#[test]
fn a_sketch_whose_spline_crosses_itself_extrudes_both_regions() {
    let (both, low, high) = ([UNDER_THE_CROSSING, LOOP_ABOVE_IT], [UNDER_THE_CROSSING], [LOOP_ABOVE_IT]);
    let picks: [(Value, &[(f64, u64)]); 7] = [
        (json!(null), &both),
        (json!([{"point": [15, 3]}]), &low),
        (json!([{"point": [15, 20]}]), &high),
        (json!([{"curves": ["s1", "base"]}]), &low),
        (json!([{"curves": ["s1"]}]), &high),
        (json!([0]), &high),
        (json!([1]), &low),
    ];
    for (profiles, want) in picks {
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut s, "sketch.spline.control_point", json!({"points": [[0, 0], [80, 40], [-50, 40], [30, 0]], "degree": 3}));
        run(&mut s, "sketch.line", json!({"points": [[30, 0], [0, 0]], "ids": ["base"]}));
        run(&mut s, "sketch.finish", json!({}));
        let mut extrude = json!({"sketch": "S", "distance": 10, "body_name": "B"});
        if !profiles.is_null() {
            extrude["profiles"] = profiles.clone();
        }
        run(&mut s, "solid.extrude", extrude);
        same_bodies(&profiles.to_string(), &measured(&mut s), want);
    }
}

/// `sketch.inspect` of the sketch of #41751 gives each region's boundary as trimmed pieces: they join end
/// to end, the loop is one piece from the crossing back to it, and the two regions have the spline
/// once between them. It crosses itself where t (1 - t) = 1/14 in x = 240 t - 630 t^2 + 420 t^3 and
/// y = 120 t (1 - t), at (15, 60/7).
#[test]
fn inspecting_a_spline_that_crosses_itself_gives_the_pieces_of_both_regions() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.spline.control_point", json!({"points": [[0, 0], [80, 40], [-50, 40], [30, 0]], "degree": 3}));
    run(&mut s, "sketch.line", json!({"points": [[30, 0], [0, 0]], "ids": ["base"]}));
    run(&mut s, "sketch.finish", json!({}));
    let said = run(&mut s, "sketch.inspect", json!({"sketch": "S"}));
    let regions = said["profiles"].as_array().expect("profiles");
    assert_eq!(regions.len(), 2, "{said}");
    let pair = |v: &Value| [v[0].as_f64().unwrap(), v[1].as_f64().unwrap()];
    let near = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).abs() < 1e-5 && (a[1] - b[1]).abs() < 1e-5;
    let mut spline = Vec::new();
    for region in regions {
        let pieces = region["outer_pieces"].as_array().expect("pieces");
        assert!(!pieces.is_empty(), "{region}");
        for (piece, next) in pieces.iter().zip(pieces.iter().cycle().skip(1)) {
            assert!(near(pair(&piece["end"]), pair(&next["start"])), "{piece} and {next}");
            if piece["curve"] != "base" {
                let [from, to] = pair(&piece["params"]);
                spline.push([from.min(to), from.max(to)]);
            }
        }
        if let [only] = &pieces[..] {
            assert!(near(pair(&only["start"]), [15.0, 60.0 / 7.0]), "{only}");
        }
    }
    spline.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let half = (5.0_f64 / 28.0).sqrt();
    let want = [[0.0, 0.5 - half], [0.5 - half, 0.5 + half], [0.5 + half, 1.0]];
    assert!(spline.len() == 3 && spline.iter().zip(want).all(|(g, w)| near(*g, w)), "{spline:?}, wanted {want:?}");
}

/// Designs the SolidCraft 0.74.0 release CLI saved with the sketch of #41751, when it had only the
/// loop, as chords (3621.931912 mm³, 341 faces). They open as saved and say what came out
/// differently; Undo shows them rebuilt:
/// (The loop is one wall: a sketch saved before loops were cut at their corner keeps it so.)
/// - `extrude-self-crossing-spline-0.74.0.sc`, the whole sketch extruded: both regions.
/// - `extrude-self-crossing-spline-picked-0.74.0.sc`, the loop picked by a point in it, which is
///   saved as its curve: still the loop.
/// - `loft-self-crossing-spline-0.74.0.sc`, a loft from the whole sketch to a circle: refused, as
///   from any sketch of two regions, so its body is kept as saved and the open says that the loft
///   can't be rebuilt. After Undo it builds again with the loop picked as its section.
#[test]
fn designs_0_74_0_saved_with_one_region_of_a_self_crossing_spline_open_as_saved() {
    const LOFT_REFUSED: &str = "Loft1 can't be rebuilt in this version (each loft section must be one profile)";
    let saved = [(3621.931912280391, 341)];
    let loop_as_one = (LOOP_ABOVE_IT.0, 3);
    for (file, was, says, rebuilt) in [
        ("extrude-self-crossing-spline-0.74.0.sc", saved, "B came out differently", vec![UNDER_THE_CROSSING, loop_as_one]),
        ("extrude-self-crossing-spline-picked-0.74.0.sc", saved, "B came out differently", vec![loop_as_one]),
        ("loft-self-crossing-spline-0.74.0.sc", [(6767.729882527476, 341)], LOFT_REFUSED, vec![]),
    ] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
        let mut opened = crate::session();
        opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
        run(&mut opened, "doc.open", json!({"path": path}));
        same_bodies(&format!("{file} at once"), &measured(&mut opened), &was);
        let said = opened.settle_recheck(true).join(" ");
        assert!(said.contains(says), "{file}: {said}");
        let kept = measured(&mut opened);
        assert!(kept.iter().any(|b| (b.0 - was[0].0).abs() < 1e-3 && b.1 == was[0].1), "{file}: {kept:?} after {said}");
        run(&mut opened, "edit.undo", json!({}));
        same_bodies(&format!("{file} rebuilt"), &measured(&mut opened), &rebuilt);
        if says == LOFT_REFUSED {
            assert!(said.contains("The body as it was saved is kept"), "{said}");
            let sections = json!([{"sketch": "S", "profiles": [{"point": [15, 20]}]}, {"sketch": "T"}]);
            let params = json!({"sections": sections, "operation": "new"});
            run(&mut opened, "timeline.redefine", json!({"feature": "Loft1", "command": "solid.loft", "params": params}));
            // 30 mm from the loop to a circle of radius 6: between the prisms on the two.
            let made = measured(&mut opened);
            let (circle, whole) = (std::f64::consts::PI * 36.0 * 30.0, LOOP_ABOVE_IT.0 * 3.0);
            assert!(made.len() == 1 && made[0].0 > circle && made[0].0 < whole && made[0].1 < 10, "{made:?}");
        }
    }
    crate::wait_for_kept_designs();
}

/// #45052's closed spline of one span: a drop with one sharp corner, at (100, 0).
const DROP: [[f64; 2]; 4] = [[100.0, 0.0], [160.0, 50.0], [160.0, 0.0], [100.0, 0.0]];

/// A sketch S of the closed control spline `points`, extruded 10 mm with `extra`.
fn closed_spline(points: &[[f64; 2]], extra: Value) -> Session {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    let command = if points.len() > 4 { "sketch.spline.control_point_5" } else { "sketch.spline.control_point" };
    run(&mut s, command, json!({"points": points}));
    run(&mut s, "sketch.finish", json!({}));
    let mut extrude = json!({"sketch": "S", "distance": 10, "body_name": "P"});
    for (key, value) in extra.as_object().into_iter().flatten() {
        extrude[key.as_str()] = value.clone();
    }
    run(&mut s, "solid.extrude", extrude);
    s
}

/// #45052: the upright edge at the corner of a closed spline of one span is between two walls, and is
/// rounded and chamfered, whichever way round the spline is drawn. The wall was one face with the edge
/// on both its sides, and both were refused. 4496.030 and 4429.220 mm³ are the area inside the curve
/// (450 mm²) less what the arc that touches both its ends cuts off; the others are what 0.78.0 gives
/// with the spline broken in two in the sketch.
#[test]
fn the_corner_of_a_closed_spline_is_rounded_and_chamfered_either_way_round() {
    let mut quintic = vec![[100.0, 0.0], [130.0, 45.0], [160.0, 60.0], [185.0, 20.0], [165.0, -10.0], [100.0, 0.0]];
    let mut drop = DROP.to_vec();
    let corner = json!([[100, 0, 5]]);
    for way in ["as drawn", "turned"] {
        for (what, points, step, want) in [
            ("the drop", &drop, None, (4500.0, 4)),
            ("round 0.5", &drop, Some(("solid.fillet", json!({"edges": corner, "radius": 0.5}))), (4496.029838, 5)),
            ("round 2", &drop, Some(("solid.fillet", json!({"edges": corner, "radius": 2}))), (4429.220030, 5)),
            ("chamfer 0.5", &drop, Some(("solid.chamfer", json!({"edges": corner, "distance": 0.5}))), (4499.192099, 5)),
            ("round the rim", &drop, Some(("solid.fillet", json!({"edges": [[137.8, 21.0, 10]], "radius": 0.5}))), (4494.428098, 6)),
            ("degree 5", &quintic, None, (15704.365079, 4)),
            ("degree 5, round 0.5", &quintic, Some(("solid.fillet", json!({"edges": corner, "radius": 0.5}))), (15702.935451, 5)),
        ] {
            let mut s = closed_spline(points, json!({}));
            if let Some((command, params)) = step {
                run(&mut s, command, params);
            }
            same_bodies(&format!("{what}, {way}"), &measured(&mut s), &[want]);
        }
        drop.reverse();
        quintic.reverse();
    }
}

/// Such a spline whose ends meet at angles from 5° to 178°, its two walls and a round of 0.5 mm. The
/// ends leave (100, 0) at half the angle to either side of X, 80 mm to the next point: an area of
/// 960 mm² times the sine of the angle. At 5° the one wall was refused. Below about 12° the round is
/// refused beside two walls too.
#[test]
fn a_closed_spline_is_two_walls_at_any_corner() {
    for degrees in [5.0_f64, 11.0, 30.0, 60.0, 90.0, 120.0, 150.0, 170.0, 178.0] {
        let half = (degrees * 0.5).to_radians();
        let (x, y) = (100.0 + 80.0 * half.det_cos(), 80.0 * half.det_sin());
        let mut points = vec![[100.0, 0.0], [x, y], [x, -y], [100.0, 0.0]];
        let volume = 9600.0 * degrees.to_radians().det_sin();
        for way in ["as drawn", "turned"] {
            let mut s = closed_spline(&points, json!({}));
            same_bodies(&format!("{degrees}, {way}"), &measured(&mut s), &[(volume, 4)]);
            if degrees > 12.0 {
                run(&mut s, "solid.fillet", json!({"edges": [[100, 0, 5]], "radius": 0.5}));
                let got = measured(&mut s);
                assert!(got.len() == 1 && got[0].0 < volume + 1e-5 && got[0].0 > volume - 7.0 && got[0].1 == 5, "{degrees}, {way}: {got:?}");
            }
            points.reverse();
        }
    }
}

/// #45052 for the other features of the drop: an extrusion that tapers in, which 0.78.0 refused, a
/// revolve and a surface have the two walls as well.
#[test]
fn a_closed_spline_tapers_in_revolves_and_extrudes_as_a_surface_with_two_walls() {
    let mut points = DROP.to_vec();
    for way in ["as drawn", "turned"] {
        let mut s = closed_spline(&points, json!({"taper": -5}));
        same_bodies(&format!("tapered in, {way}"), &measured(&mut s), &[(4051.548871, 4)]);
        let mut s = closed_spline(&points, json!({}));
        run(&mut s, "solid.revolve", json!({"sketch": "S", "axis": "Y", "angle": 90, "operation": "new"}));
        same_bodies(&format!("revolved, {way}"), &measured(&mut s), &[(4500.0, 4), (88862.192202, 4)]);
        let mut s = closed_spline(&points, json!({}));
        run(&mut s, "surface.extrude", json!({"sketch": "S", "distance": 10}));
        let m = run(&mut s, "inspect.measure", json!({}));
        let sheet = m["bodies"].as_array().unwrap().iter().find(|b| b["volume_mm3"].is_null()).unwrap_or_else(|| panic!("{m}"));
        let area = sheet["area_mm2"].as_f64().unwrap();
        assert!((area - 1049.041031).abs() < 1e-3 && sheet["faces"] == 2, "{way}: {sheet}");
        points.reverse();
    }
}

/// The corner of the loop a spline makes where it crosses itself is rounded too (#45052). To 0.77.0 the
/// loop was chords, whose round was 3621.725 mm³; in 0.78.0 it was one wall, and refused.
#[test]
fn the_corner_of_a_loop_where_a_spline_crosses_itself_is_rounded() {
    let mut s = crate::session();
    closed_cubic(&mut s, "S", 0.0, [[0.0, 0.0], [80.0, 40.0], [-50.0, 40.0], [30.0, 0.0]]);
    run(&mut s, "solid.extrude", json!({"sketch": "S", "profiles": [{"point": [15, 20]}], "distance": 10, "body_name": "B"}));
    run(&mut s, "solid.fillet", json!({"edges": [[15, 60.0 / 7.0, 5]], "radius": 0.5}));
    same_bodies("the loop", &measured(&mut s), &[(3621.882464, 5)]);
}

/// The design `file` of the drop, saved by a release CLI, opens with the body `was` it was saved with and
/// says that it came out differently; Undo shows it rebuilt, as `rebuilt`, with no feature failed.
fn opens_as_saved_and_rebuilds(file: &str, was: (f64, u64), rebuilt: (f64, u64)) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut opened, "doc.open", json!({"path": path}));
    same_bodies("at once", &measured(&mut opened), &[was]);
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("P came out differently"), "{said}");
    same_bodies("as saved", &measured(&mut opened), &[was]);
    run(&mut opened, "edit.undo", json!({}));
    let results: Vec<_> = opened.model.results.iter().map(|r| (r.name.clone(), r.error.clone(), r.warning.clone())).collect();
    same_bodies(&format!("rebuilt, {results:?}"), &measured(&mut opened), &[rebuilt]);
    assert!(results.iter().all(|(_, error, _)| error.is_none()), "{results:?}");
    crate::wait_for_kept_designs();
}

/// A wall of chords with the corner rounded, 0.5 mm. The round is there again, exact; 0.78.0 lost it
/// (#45052).
#[test]
fn a_design_0_77_0_saved_with_a_round_on_a_closed_splines_corner_keeps_it() {
    opens_as_saved_and_rebuilds("fillet-closed-spline-corner-0.77.0.sc", (4495.787213, 296), (4496.029838, 5));
}

/// Two designs with eight drops, 40 mm apart, each with something on its one wall: a sketch that projects
/// the rim and its extrusion, an open Shell, an Offset Surface, a Split Face, an Unstitch, a colour, a boss
/// on the end face and a round on the rim. One saved by 0.78.0, the splines drawn clockwise, one by 0.77.0,
/// drawn counterclockwise. A third has loops where a spline of two spans crosses itself within the first.
/// They open as saved, with nothing said, and build the same from the design alone: the walls stay one (#45052).
#[test]
fn older_designs_with_something_on_a_closed_splines_one_wall_keep_it() {
    // Volume and faces of each closed body, then area and faces of each sheet.
    let drops = [
        ("P0", 4500.0, 3),
        ("X0", 2250.0, 3),
        ("P1", 225.0, 3),
        ("P1 (1)", 225.0, 3),
        ("P2", 4500.0, 3),
        ("P3", 4500.0, 4),
        ("P5", 4500.0, 3),
        ("P6", 4537.699112, 5),
        ("P7", 4494.428098, 4),
    ];
    let sheets = [("X2", 1125.767, 1), ("P4", 900.0, 2), ("X4", 1049.041031, 1)];
    let loops = [
        ("P0", 3622.089663, 3),
        ("X0", 1811.044832, 3),
        ("P1", 181.104483, 3),
        ("P1 (1)", 181.104483, 3),
        ("P2", 3622.089663, 3),
        ("P3", 3622.089663, 4),
        ("P5", 3622.089663, 3),
        ("P6", 3659.788775, 5),
        ("P7", 3618.375362, 4),
    ];
    let loop_sheets = [("X2", 801.398105, 1), ("P4", 724.417933, 2), ("X4", 699.51524, 1)];
    let holds = |what: &str, s: &mut Session, drops: &[(&str, f64, u64)], sheets: &[(&str, f64, u64)]| {
        for r in &s.model.results {
            assert!(r.error.is_none(), "{what}: {}: {:?}", r.name, r.error);
        }
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), drops.len() + sheets.len(), "{what}: {m}");
        for (key, near, wanted) in [("volume_mm3", 1e-3, drops), ("area_mm2", 2e-3, sheets)] {
            for (name, size, faces) in wanted {
                let b = bodies.iter().find(|b| b["name"] == *name).unwrap_or_else(|| panic!("{what}: no {name}"));
                assert!((b[key].as_f64().unwrap() - size).abs() < near && b["faces"] == *faces, "{what}: {name}: {b}");
            }
        }
    };
    for (file, solid, sheet) in [
        ("one-wall-spline-0.78.0.sc", &drops, &sheets),
        ("one-wall-spline-0.77.0.sc", &drops, &sheets),
        ("one-wall-spline-of-two-spans-0.78.0.sc", &loops, &loop_sheets),
    ] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
        let mut opened = crate::session();
        opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
        run(&mut opened, "doc.open", json!({"path": path}));
        let said = opened.settle_recheck(true).join(" ");
        assert!(!said.contains("differently"), "{file}: {said}");
        holds(&format!("{file} opened"), &mut opened, solid, sheet);
        // Without the saved model, and once more as this version saves it.
        let mut again = crate::session_new(solidcraft_doc::Document::from_json(&opened.doc.to_json()).unwrap());
        holds(&format!("{file} built"), &mut again, solid, sheet);
        crate::wait_for_kept_designs();
    }
}

/// What opening a design saved by 0.78.0 says and builds where a spline of two spans crosses itself within
/// the first: eight such loops 40 mm apart, each with something on its one wall, as in
/// `older_designs_with_something_on_a_closed_splines_one_wall_keep_it`. Prints it, for a run by hand.
#[test]
#[ignore = "prints what a design opens as, for a run by hand"]
fn what_opens_of_a_loop_within_a_spline_of_two_spans() {
    let file = "one-wall-spline-of-two-spans-0.78.0.sc";
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
    let print = |what: &str, s: &mut Session| {
        for r in &s.model.results {
            let said = r.error.as_ref().map_or_else(|| format!("{:?}", r.warning), |e| format!("FAILED: {e}"));
            println!("KCI {what}: {}: {said}", r.name);
        }
        let m = run(s, "inspect.measure", json!({}));
        for b in m["bodies"].as_array().unwrap() {
            println!("KCI {what}: body {}: {} mm3, {} mm2, {} faces", b["name"], b["volume_mm3"], b["area_mm2"], b["faces"]);
        }
    };
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut opened, "doc.open", json!({"path": path}));
    println!("KCI said on opening: {:?}", opened.settle_recheck(true));
    print("opened", &mut opened);
    let mut again = crate::session_new(solidcraft_doc::Document::from_json(&opened.doc.to_json()).unwrap());
    print("built", &mut again);
    crate::wait_for_kept_designs();
}

/// The wall in one face, red, with the rim rounded, 0.5 mm, saved by 0.78.0: it stays as it was, with
/// nothing said.
#[test]
fn a_design_0_78_0_saved_with_a_round_on_a_closed_splines_rim_stays_as_it_was() {
    unchanged_when_opened("fillet-closed-spline-rim-0.78.0.sc", (4494.428098, 4));
}

/// A pocket cut from a plane that touches the drop's one wall, saved by 0.78.0: the plane keeps its pick.
#[test]
fn a_design_0_78_0_saved_with_a_plane_on_a_closed_splines_wall_stays_as_it_was() {
    unchanged_when_opened("plane-closed-spline-wall-0.78.0.sc", (4490.595646, 5));
}

fn unchanged_when_opened(file: &str, want: (f64, u64)) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut opened, "doc.open", json!({"path": path}));
    let said = opened.settle_recheck(true).join(" ");
    assert!(!said.contains("differently") && !said.contains("can't be rebuilt"), "{said}");
    same_bodies("opened", &measured(&mut opened), &[want]);
    let mut again = crate::session_new(solidcraft_doc::Document::from_json(&opened.doc.to_json()).unwrap());
    same_bodies("built", &measured(&mut again), &[want]);
    for r in &again.model.results {
        assert!(r.error.is_none(), "{}: {:?}", r.name, r.error);
    }
    crate::wait_for_kept_designs();
}

/// The round 0.77.0 saved on the drop's corner names two of the strips its wall was. It is on the upright
/// edge its pick lies on, between the two walls of the same curve, and only there: not with the pick on
/// the smooth edge half-way round or on no edge, nor where the edge ran another way, the body has
/// moved, or the name is another curve's (#45052).
#[test]
fn a_round_named_by_a_closed_splines_strips_is_on_the_edge_picked() {
    let mut s = closed_spline(&DROP, json!({}));
    run(&mut s, "solid.fillet", json!({"edges": [[100, 0, 5]], "radius": 0.5}));
    let strips = json!(["F2:side:s1#1|F2:side:s1#2"]);
    let (corner, up, low) = (json!([[100.0, 0.0, 5.0]]), json!([0.0, 0.0, 1.0]), json!([100.0, 0.0, 0.0]));
    for (what, name, pick, dir, min, says) in [
        ("as 0.77.0 saved it", &strips, &corner, &up, &low, None),
        ("other strips", &json!(["F2:side:s1#1|F2:side:s1#296"]), &corner, &up, &low, None),
        ("half-way round", &strips, &json!([[145.0, 18.75, 5.0]]), &up, &low, Some("smooth")),
        ("on no edge", &strips, &json!([[120.0, 14.0, 5.0]]), &up, &low, Some("reselect")),
        ("another way", &strips, &corner, &json!([1.0, 0.0, 0.0]), &low, Some("reselect")),
        ("moved", &strips, &corner, &up, &json!([90.0, 0.0, 0.0]), Some("reselect")),
        ("another curve", &json!(["F2:side:s2#1|F2:side:s2#2"]), &corner, &up, &low, Some("reselect")),
    ] {
        let mut design: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
        let fillet = design["features"].as_array_mut().unwrap().last_mut().unwrap();
        fillet["edge_names"] = name.clone();
        fillet["edges"] = pick.clone();
        fillet["edge_refs"] = json!([{"dir": dir, "min": min, "max": [145.0, 22.22203221243066, 10.0]}]);
        let mut opened = crate::session_new(solidcraft_doc::Document::from_json(&design.to_string()).unwrap());
        let error = last_error(&opened);
        match says {
            None => {
                assert_eq!(error, None, "{what}");
                same_bodies(what, &measured(&mut opened), &[(4496.029838, 5)]);
            }
            Some(says) => assert!(error.as_ref().is_some_and(|e| e.contains(says)), "{what}: {error:?}"),
        }
    }
}

/// A sketch `name` on the plane `offset` mm over XY of one cubic control spline, closed by a line.
fn closed_cubic(s: &mut Session, name: &str, offset: f64, points: [[f64; 2]; 4]) {
    let plane = if offset == 0.0 { json!({"plane": "XY", "name": name}) } else { json!({"plane": "XY", "offset": offset.to_string(), "name": name}) };
    run(s, "sketch.create", plane);
    run(s, "sketch.spline.control_point", json!({"points": points, "degree": 3}));
    run(s, "sketch.line", json!({"points": [points[3], points[0]], "infer": false}));
    run(s, "sketch.finish", json!({}));
}

/// A spline whose loop meets itself at 9.4° extrudes: over the loop as one closed wall, which turns
/// back there by more than 170°, SMLib's check refused the body ("Bad NonMonotonic CPts"). The
/// volumes are the curve's integrals between its passes of the crossing and of the line. The loop
/// (6.914) lies outside the region it touches (92.635). That one came out as 85.720 before #41751:
/// its two parts of the curve were joined through the loop, which was taken off it.
#[test]
fn a_spline_whose_loop_closes_narrowly_extrudes_every_region() {
    let mut s = crate::session();
    closed_cubic(&mut s, "S", 0.0, [[0.157, 19.669], [18.314, -3.433], [-29.985, -9.685], [1.686, -1.327]]);
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 10, "body_name": "B", "operation": "new"}));
    let got: Vec<f64> = measured(&mut s).iter().map(|b| b.0).collect();
    let want = [6.914172, 92.634569, 415.323017];
    assert!(got.len() == 3 && got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-3), "{got:?}, wanted {want:?}");
}

/// The same for other features from such a loop alone. It is x = 20 + 2 (t^3 - t),
/// y = k (1/4 - t^2) for t from -1 to 1, which closes at 9.4° and has an area of 16/15 k:
/// extruded, lofted straight up to the same loop, and revolved about Y, 20 mm from its middle.
#[test]
fn a_loop_that_closes_narrowly_extrudes_lofts_and_revolves() {
    let points = [[19.538, -23.353412], [23.395333, 15.893295], [16.604667, 15.893295], [20.462, -23.353412]];
    let area = 25.948236;
    let at = json!([{"point": [20, 0]}]);
    for (feature, params, want) in [
        ("solid.extrude", json!({"sketch": "S", "profiles": at, "distance": 10}), 10.0 * area),
        ("solid.loft", json!({"sections": [{"sketch": "S", "profiles": at}, {"sketch": "T", "profiles": at}], "operation": "new"}), 10.0 * area),
        ("solid.revolve", json!({"sketch": "S", "profiles": at, "axis": "Y"}), 40.0 * std::f64::consts::PI * area),
    ] {
        let mut s = crate::session();
        closed_cubic(&mut s, "S", 0.0, points);
        closed_cubic(&mut s, "T", 10.0, points);
        run(&mut s, feature, params);
        let got = measured(&mut s);
        assert!(got.len() == 1 && (got[0].0 - want).abs() < 1e-5 * want, "{feature}: {got:?}, wanted {want}");
    }
}

/// #42200: a loop that closes at 2.4°. Cut half-way, its two walls ran side by side and the kernel's
/// check refused the body ("Bad Gap"). The volumes are the curve's integrals.
#[test]
fn a_spline_whose_loop_is_a_thin_sliver_extrudes_every_region() {
    let mut s = crate::session();
    closed_cubic(&mut s, "S", 0.0, [[21.391, 7.17], [0.529, -2.092], [4.968, -1.446], [35.138, 14.208]]);
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 10, "body_name": "B", "operation": "new"}));
    let got: Vec<f64> = measured(&mut s).iter().map(|b| b.0).collect();
    let want = [0.700483, 1.285498, 20.194905];
    assert!(got.len() == 3 && got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-5), "{got:?}, wanted {want:?}");
}

/// #42200: a lone loop that closes at 1.5°, extruded, lofted straight up to the same loop, and revolved
/// about Y, 20 mm from its middle. Cut half-way it was refused in all three.
#[test]
fn a_loop_that_closes_at_a_degree_and_a_half_extrudes_lofts_and_revolves() {
    let points = [[19.538, -146.669], [23.395, 99.816], [16.605, 99.816], [20.462, -146.669]];
    let at = json!([{"point": [20, 0]}]);
    let sections = json!([{"sketch": "S", "profiles": at}, {"sketch": "T", "profiles": at}]);
    for (feature, params, want) in [
        ("solid.extrude", json!({"sketch": "S", "profiles": at, "distance": 10}), 1629.419496),
        ("solid.loft", json!({"sections": sections, "operation": "new"}), 1629.419496),
        ("solid.revolve", json!({"sketch": "S", "profiles": at, "axis": "Y"}), 20475.889271),
    ] {
        let mut s = crate::session();
        closed_cubic(&mut s, "S", 0.0, points);
        closed_cubic(&mut s, "T", 10.0, points);
        run(&mut s, feature, params);
        let got = measured(&mut s);
        assert!(got.len() == 1 && (got[0].0 - want).abs() < 1e-5 * want, "{feature}: {got:?}, wanted {want}");
    }
}
