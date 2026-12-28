//! Profiles picked by the curves around them stay the same region when a parameter moves the
//! sketch, where a pick by point can land in another region.

use cad_geom::det::DetMath;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::{MeshGeom, Region2Geom};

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

fn plate_with_crossing_splines(rotated: bool, square: bool, control_x: f64) -> Session {
    let dy = if rotated { 1000. } else { 0. };
    let point = |x: f64, y: f64| if rotated { [(x - 0.75 * y) / 1.25, (y + 0.75 * x) / 1.25 + dy] } else { [x, y] };
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 100, "width": 100, "height": 10, "corner": [-50, dy - 50., -10]}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    if square {
        let (lo, hi) = (dy - 40., dy + 40.);
        run(&mut s, "sketch.line", json!({"points": [[-40, lo], [40, lo], [40, hi], [-40, hi]], "closed": true}));
    }
    for x in [control_x, 7.] {
        let points = [point(0., 0.), point(x, 5.), point(14., 0.), point(20., 0.)];
        run(&mut s, "sketch.spline.control_point", json!({"points": points}));
    }
    run(&mut s, "sketch.line", json!({"points": [point(20., 0.), point(10., 30.), point(0., 0.)], "ids": ["right", "left"]}));
    s
}

fn cut_at(point: [f64; 2]) -> Value {
    json!({"sketch": "S", "profiles": [{"point": point}], "distance": 2, "direction": "negative", "operation": "cut"})
}

const CLOSE_CONTROL: f64 = 7.0000001;

fn bring_splines_together(sk: &mut solidcraft_sketch::Sketch) {
    sk.points.iter_mut().find(|p| p.pos == cad_values::Vec2::new(8., 5.)).unwrap().pos.x = CLOSE_CONTROL;
}

/// Only material below the selected region above the splines is cut (#31524).
#[test]
fn a_cut_above_crossing_splines_leaves_the_surrounding_square_alone() {
    for (rotated, square, pick) in [
        (false, true, [10., 15.]),
        (false, false, [10., 15.]),
        (false, true, [19.85, 0.0015]),
        (true, true, [-1., 1018.]),
        (true, false, [-1., 1018.]),
    ] {
        let mut s = plate_with_crossing_splines(rotated, square, 8.);
        run(&mut s, "sketch.finish", json!({}));
        let profiles = &s.model.state().sketches[0].profiles;
        assert_eq!(profiles.len(), if square { 4 } else { 3 });
        let mut hits = profiles.iter().filter(|p| p.contains(cad_values::Vec2::new(pick[0], pick[1])));
        // Subtract the integral under one cubic and the lens above it from the triangle.
        let area = 300. - 25.5 - 0.493_570_545_558_63;
        assert!((hits.next().unwrap().area - area).abs() < 1e-7);
        assert!(hits.next().is_none());
        run(&mut s, "solid.extrude", cut_at(pick));
        assert_eq!(last_error(&s), None);
        let mut reopened = crate::session_new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
        for session in [&mut s, &mut reopened] {
            let measured = run(session, "inspect.measure", json!({}));
            let removed = 100_000.0 - measured["total"]["volume_mm3"].as_f64().unwrap();
            assert!((removed - 2. * area).abs() < 1e-4, "removed {removed} mm³");
            if !rotated {
                use solidcraft_kernel::PointClass::{Inside, Outside};
                let body = &session.model.state().bodies[0].body;
                for (x, z, want) in [(10., -1., Outside), (10., -3., Inside), (-20., -1., Inside)] {
                    assert_eq!(body.classify_point(cad_values::Vec3::new(x, 15., z)).unwrap(), want);
                }
            }
        }
    }
}

fn plate_with_square() -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 600, "width": 600, "height": 10, "corner": [-300, -300, -10]}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[-40, -40], [60, -40], [60, 60], [-40, 60]], "closed": true}));
    s
}

fn cut_material(s: &mut Session) {
    run(s, "solid.extrude", json!({"sketch": "S", "distance": 2, "direction": "negative", "operation": "cut"}));
    assert_eq!(last_error(s), None);
}

/// The fit spline doubles back on y = x/2 + 2.5. It crosses the left side but encloses no area.
#[test]
fn a_retraced_fit_spline_does_not_stop_a_cut_across_both_lenses() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 100, "width": 100, "height": 10, "corner": [-50, -50, -10]}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.spline.control_point", json!({"points": [[0, 0], [8, 5], [14, 4], [20, 0]]}));
    run(&mut s, "sketch.spline.control_point", json!({"points": [[0, 0], [6.4, 4], [15, 5], [20, 0]]}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[3, 4], [9, 7], [-3, 1]]}));
    run(&mut s, "sketch.line", json!({"points": [[20, 0], [10, 30], [0, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(s.model.state().sketches[0].profiles.len(), 3);
    cut_material(&mut s);
    // The triangle less the integral under the first cubic, plus the lens below it on the left.
    let removed = 100_000. - exact_volumes(&s)[0];
    assert!((removed - 2. * (300. - 44.7 + 0.744_879_527_277)).abs() < 1e-5, "{removed}");

    // Rounding the fit controls far from the origin must not create another region.
    let mut translated = s.model.state().sketches[0].sketch.clone();
    for p in &mut translated.points {
        p.pos.y += 10_000.;
    }
    let result = solidcraft_sketch::find_profiles_checked(&translated);
    assert!(result.unresolved_curves.is_empty());
    assert_eq!(result.profiles.len(), 3);
}

#[test]
fn a_fit_spline_across_a_thin_lens_keeps_the_whole_hole_in_a_default_cut() {
    let mut s = plate_with_square();
    run(&mut s, "sketch.spline.control_point", json!({"points": [[0, 0], [7.263, 2.9897], [12.6037, 4.2005], [20, 0]]}));
    run(&mut s, "sketch.spline.control_point", json!({"points": [[0, 0], [6.8298, 2.9416], [12.6037, 4.2005], [20, 0]]}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[8.5, 10.9], [4, 10.3], [18.6, 1.2], [20.9, 15.3], [3.7, -0.3]]}));
    run(&mut s, "sketch.finish", json!({}));
    let profiles = &s.model.state().sketches[0].profiles;
    assert_eq!(profiles.len(), 9);
    for p in profiles {
        assert!(p.interior_probe().is_some_and(|q| p.contains(q)), "no interior point for {} mm²", p.area);
    }
    cut_material(&mut s);
    // Integrating y dx around the eight inner regions gives their combined area.
    let removed = 3_600_000. - exact_volumes(&s)[0];
    assert!((removed - 2. * (10_000. - 160.991_297_712_34)).abs() < 1e-5, "{removed}");
    let body = &s.model.state().bodies[0].body;
    assert_eq!(body.classify_point(cad_values::Vec3::new(19., 0.54074, -1.)).unwrap(), solidcraft_kernel::PointClass::Inside);
}

#[test]
fn a_circle_crossing_both_splines_near_their_common_end_keeps_the_point_pick() {
    let mut s = plate_with_square();
    run(&mut s, "sketch.line", json!({"points": [[20, 0], [10.965936587888269, 26.561779498083474], [0, 0]]}));
    run(
        &mut s,
        "sketch.spline.control_point",
        json!({"points": [[0, 0], [3.4457773775756166, 5.032129059966737], [10.838093351804831, -1.784501915423155], [20, 0]]}),
    );
    run(&mut s, "sketch.circle.center", json!({"center": [1.030315374948933, 2.6038693586170023], "radius": 2.795820210393384}));
    run(
        &mut s,
        "sketch.spline.control_point",
        json!({"points": [[0, 0], [4.117540734004351, 6.013155846347292], [10.995746586136816, -1.7074326588282123], [20, 0]]}),
    );
    run(&mut s, "sketch.finish", json!({}));
    // At x = 0.002 the splines pass through y = 0.002918774 and 0.002919354.
    // The short arc between the two crossings closes a lens outside the circle.
    let profiles = &s.model.state().sketches[0].profiles;
    let mut hits = profiles.iter().filter(|p| p.contains(cad_values::Vec2::new(0.002, 0.002_919_064)));
    let lens = hits.next().unwrap();
    assert!(hits.next().is_none());
    assert!(lens.area > 0. && lens.area < 1e-9, "{}", lens.area);
    assert_eq!(profiles.iter().filter(|p| p.contains(cad_values::Vec2::new(-20., 15.))).count(), 1);
    let pick = [12.162523802550043, 10.957118204194172];
    run(&mut s, "solid.extrude", cut_at(pick));
    assert_eq!(last_error(&s), None);
    // The two sides, the circle arc and the upper cubic bound the cut.
    let removed = 3_600_000. - exact_volumes(&s)[0];
    assert!((removed - 2. * 239.863_272_869_439).abs() < 1e-5, "{removed}");
    let body = &s.model.state().bodies[0].body;
    assert_eq!(body.classify_point(cad_values::Vec3::new(pick[0], pick[1], -1.)).unwrap(), solidcraft_kernel::PointClass::Outside);
    assert_eq!(body.classify_point(cad_values::Vec3::new(2.5, 4., -1.)).unwrap(), solidcraft_kernel::PointClass::Inside);
}

fn plate_with_splines(half: f64, splines: &[[[f64; 2]; 4]]) -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 2. * half, "width": 2. * half, "height": 10, "corner": [-half, -half, -10]}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    for points in splines {
        run(&mut s, "sketch.spline.control_point", json!({"points": points}));
    }
    s
}

fn check_cut_and_reopen(s: &Session, initial: f64, area: f64) {
    let reopened = crate::session_new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
    for model in [s, &reopened] {
        assert_eq!(last_error(model), None);
        let volumes = exact_volumes(model);
        assert_eq!(volumes.len(), 1);
        let removed = initial - volumes[0];
        assert!((removed - 2. * area).abs() < 1e-5, "{removed}");
    }
}

#[test]
fn a_divider_just_past_a_spline_keeps_the_cut_on_the_picked_side() {
    // At x = 1.5 the lower curve is at y = 0.375. Integrate the gap
    // x (3 - x)² / 9 on each side of the divider.
    for (pick, area) in [([1., 0.6], 0.515625), ([2., 0.3], 0.234375)] {
        let splines = [1., 2.].map(|h| [[0., 0.], [1., h], [2., 0.], [3., 0.]]);
        let mut s = plate_with_splines(50., &splines);
        run(&mut s, "sketch.line", json!({"points": [[1.5, 0.3749995], [1.5, 1.]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", cut_at(pick));
        check_cut_and_reopen(&s, 100_000., area);
    }
}

fn crossing_lens(scale: f64) -> Session {
    let controls = [
        [[0., 0.], [6.585505923561689, 2.2687112502969864], [11.55087616705159, -0.39905629729408343], [20., 0.]],
        [[0., 0.], [6.75393019219173, 2.3267335248950416], [12.34047282979861, -0.3617632564035186], [20., 0.]],
    ];
    let splines = controls.map(|points| points.map(|[x, y]| [x * scale, y * scale]));
    let mut s = plate_with_splines(300., &splines);
    run(&mut s, "sketch.finish", json!({}));
    s
}

fn lens_spans(count: usize) -> Vec<String> {
    [vec!["s1".into(); count], vec!["s2".into(); 61]].concat()
}

#[test]
fn a_saved_spline_pick_requires_the_original_span_counts() {
    let mut s = crossing_lens(1.);
    run(&mut s, "solid.extrude", cut_at([11.727632000631534, 0.4581114642577448]));
    let id = s.doc.features.last().unwrap().id;
    // The span counts saved by 0.69.0 for the larger of the two regions.
    let saved = |count| ProfileSel::Curves { loops: vec![lens_spans(count)], sides: vec![], holes: vec![] };
    let ss = &s.model.state().sketches[0];
    assert!(solidcraft_doc::profile_selection_indices(ss, &saved(60)).is_err());
    let FeatureKind::Extrude { profiles, .. } = &mut s.doc_mut().feature_mut(id).unwrap().kind else { panic!("an extrude") };
    *profiles = saved(60);
    s.refresh();
    check_cut_and_reopen(&s, 3_600_000., 0.746_233_904_518);
    let ss = &s.model.state().sketches[0];
    let (found, _) = solidcraft_doc::profile_selection_indices_lenient(ss, &saved(60)).unwrap();
    assert_eq!(found.len(), 1);
    assert!((ss.profiles[found[0]].area - 0.746_233_904_518).abs() < 1e-9);
    assert!(solidcraft_doc::profile_selection_indices_lenient(ss, &saved(59)).is_err());
}

#[test]
fn a_saved_spline_pick_keeps_an_interior_circle_as_a_hole() {
    let mut s = crossing_lens(1.);
    let id = s.model.state().sketches[0].feature;
    let sk = s.doc_mut().sketch_mut(id).unwrap();
    sk.add_circle(cad_values::Vec2::new(11.727632, 0.458111), 0.01, None, None).unwrap();
    s.refresh();
    let ss = &s.model.state().sketches[0];
    let saved = ProfileSel::Curves { loops: vec![lens_spans(60)], sides: vec![], holes: vec![] };
    let (found, _) = solidcraft_doc::profile_selection_indices_lenient(ss, &saved).unwrap();
    assert_eq!(found.len(), 1);
    let region = &ss.profiles[found[0]];
    assert_eq!(region.hole_curves.len(), 1);
    assert!((region.area - (0.746_233_904_518 - std::f64::consts::PI * 0.01 * 0.01)).abs() < 1e-9);
}

#[test]
fn a_saved_lens_keeps_both_parts_and_the_sides_of_an_independent_disc() {
    use cad_values::Vec2;
    use solidcraft_doc::{CurveSide, SidedCurve};
    let mut s = crossing_lens(1.);
    let id = s.model.state().sketches[0].feature;
    let sk = s.doc_mut().sketch_mut(id).unwrap();
    // The line starts between s1 and a sampled chord. It reaches
    // both splines but only one of the two sampled outlines.
    sk.add_line(Vec2::new(9.204224914803087, 0.71136265394809), Vec2::new(9.204224914803087, 2.), None, None, None).unwrap();
    sk.add_circle(Vec2::new(25., 0.), 1., None, None).unwrap();
    s.refresh();
    let ss = &s.model.state().sketches[0];
    let saved = ProfileSel::Curves {
        loops: vec![lens_spans(60), vec!["c1".into()]],
        holes: vec![],
        sides: vec![vec![], vec![SidedCurve { curve: "c1".into(), side: CurveSide::Inside, spline: false }]],
    };
    let (found, _) = solidcraft_doc::profile_selection_indices_lenient(ss, &saved).unwrap();
    assert_eq!(found.len(), 3);
    for point in [Vec2::new(6.23449363278, 0.94), Vec2::new(11.72763200063, 0.45811146426), Vec2::new(25., 0.)] {
        assert!(found.contains(&solidcraft_doc::sketch::profile_at_point(&ss.profiles, point).unwrap()));
    }
}

#[test]
fn a_saved_whole_boundary_cannot_choose_between_two_lenses() {
    let mut s = plate_with_splines(
        3000.,
        &[[[0., 0.], [1000., -0.0002], [2000., 0.0004], [3000., 0.]], [[0., 0.], [1000., 0.0002], [2000., -0.0004], [3000., 0.]]],
    );
    run(&mut s, "sketch.finish", json!({}));
    let ss = &s.model.state().sketches[0];
    assert_eq!(ss.profiles.len(), 2);
    let saved =
        ProfileSel::WholeBoundaries { profiles: vec![solidcraft_doc::WholeProfileBoundary { outer: vec!["s1".into(), "s2".into()], holes: vec![] }] };
    assert!(solidcraft_doc::profile_selection_indices_lenient(ss, &saved).is_err());
}

#[test]
fn a_point_pick_keeps_the_lens_beyond_a_crossing_in_the_first_chord() {
    for scale in [1., 0.1] {
        let mut s = crossing_lens(scale);
        // Integrate y dx along the two cubics on either side of x = 0.20220150119.
        // The short arcs have the same chord. Their enclosed area is positive.
        let profiles = &s.model.state().sketches[0].profiles;
        assert_eq!(profiles.len(), 2);
        assert!(profiles.iter().any(|p| (p.area / (scale * scale) - 3.957_667e-8).abs() < 1e-13));
        run(&mut s, "solid.extrude", cut_at([11.727632000631534 * scale, 0.4581114642577448 * scale]));
        check_cut_and_reopen(&s, 3_600_000., 0.746_233_904_518 * scale * scale);
    }
}

#[test]
fn a_default_cut_keeps_the_hole_where_a_third_spline_crosses_a_side_before_its_first_sample() {
    let mut s = plate_with_splines(
        300.,
        &[
            [[0., 0.], [2.1401618736031693, 4.364569213862984], [15.107441896577777, 1.909342637797276], [20., 0.]],
            [[20., 0.], [15.38813391687107, 1.7998013240087756], [2.0224760672242095, 4.124565009617689], [0., 0.]],
            [[0., 0.], [2.489263164033524, 4.364569213862984], [15.074699801721142, 1.929918697979903], [20., 0.]],
        ],
    );
    run(&mut s, "sketch.line", json!({"points": [[20, 0], [12.35607610641205, 20.849515893167517], [0, 0]]}));
    run(&mut s, "sketch.line", json!({"points": [[-40, -40], [60, -40], [60, 60], [-40, 60]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    cut_material(&mut s);
    // Subtract the integral of (upper - lower) dx from the square. The upper edge
    // switches from spline 1 to the line at x = 0.2255835150. The lower edge
    // goes from the line to spline 3 at 0.0530769815 and to spline 2 at 1.2352962088.
    check_cut_and_reopen(&s, 3_600_000., 9_823.622_869_866_47);
}

#[test]
fn a_point_above_two_splines_that_cross_near_their_common_end_keeps_the_large_region() {
    let mut s = plate_with_splines(
        300.,
        &[
            [[0., 0.], [8.327180456614656, 5.261592286157233], [14.649562815071867, -2.3430676319254795], [20., 0.]],
            [[20., 0.], [14.678536447565476, -2.3157765015036462], [9.521755188007194, 6.012635382637], [0., 0.]],
        ],
    );
    run(&mut s, "sketch.line", json!({"points": [[20, 0], [6.992317395200017, 19.016250855465845], [0, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", cut_at([8.320909966711866, 10.616145876217903]));
    // From the triangle subtract the integral of y dx along the upper boundary.
    // It changes from the first spline to the second at x = 0.03002562444.
    check_cut_and_reopen(&s, 3_600_000., 169.473_219_677_406);
}

fn plate_with_a_loop_across_a_lens(square: bool) -> Session {
    let mut s = plate_with_splines(
        300.,
        &[
            [[0., 0.], [6.809319288383802, -0.9640850238029302], [10.527930308541467, 2.1116243304747053], [20., 0.]],
            [[0., 0.], [7.098352703758015, -1.0050072915568085], [11.524763995117253, 1.889398530351174], [20., 0.]],
        ],
    );
    run(&mut s, "sketch.line", json!({"points": [[20, 0], [7.763198503663004, 27.621478929426964], [0, 0]]}));
    if square {
        run(&mut s, "sketch.line", json!({"points": [[-40, -40], [60, -40], [60, 60], [-40, 60]], "closed": true}));
    }
    let points = [
        [1.5870298671865513, 3.731054539759082],
        [15.071617648850594, 2.000096097440771],
        [5.838601188016696, 10.99232327294337],
        [8.927620562643014, 0.06165825562733662],
    ];
    run(&mut s, "sketch.spline.control_point", json!({"points": points}));
    run(&mut s, "sketch.finish", json!({}));
    s
}

#[test]
fn a_default_cut_keeps_the_loop_and_the_surrounding_area_without_an_outer_square() {
    let mut s = plate_with_a_loop_across_a_lens(false);
    let profiles = &s.model.state().sketches[0].profiles;
    let at = |x, y| solidcraft_sketch::profile_at_point(profiles, cad_values::Vec2::new(x, y)).unwrap();
    assert_ne!(at(8.7, 4.8), at(10., 15.));
    cut_material(&mut s);
    // The union reaches the lower spline. Subtract its integral from the triangle.
    check_cut_and_reopen(&s, 3_600_000., 10. * 27.621478929426964 - 4.572_255_955_193);
    let body = &s.model.state().bodies[0].body;
    for (x, y) in [(8.7, 4.8), (10., 15.)] {
        assert_eq!(body.classify_point(cad_values::Vec3::new(x, y, -1.)).unwrap(), solidcraft_kernel::PointClass::Outside);
    }
}

#[test]
fn a_default_cut_includes_the_loop_of_a_spline_that_crosses_both_sides_of_a_lens() {
    use solidcraft_kernel::PointClass::{Inside, Outside};

    let mut s = plate_with_a_loop_across_a_lens(true);
    // The part of the third spline between the two crossings still divides the lens.
    let profiles = &s.model.state().sketches[0].profiles;
    let at = |x, y| solidcraft_sketch::profile_at_point(profiles, cad_values::Vec2::new(x, y)).unwrap();
    assert_ne!(at(7., 0.1), at(10., 0.46));
    cut_material(&mut s);

    // Integrate y dx along the lower spline and between the two visits of the
    // third spline to its crossing at t = 0.271589669859568 and 0.828665495517103.
    let outside = 100. * 100. - 10. * 27.621478929426964 + 4.572_255_955_193;
    let island = 0.859_661_467_559;
    check_cut_and_reopen(&s, 3_600_000., outside + island);
    let body = &s.model.state().bodies[0].body;
    for (x, y, want) in [(8.7, 4.8, Outside), (10., 15., Inside)] {
        assert_eq!(body.classify_point(cad_values::Vec3::new(x, y, -1.)).unwrap(), want);
    }
}

#[test]
fn a_point_inside_a_self_crossing_spline_cuts_only_its_loop() {
    let mut s = plate_with_splines(
        300.,
        &[
            [[0., 0.], [0.7554773595465084, 0.4073890792400384], [1.4371706087300535, 0.4863921260145485], [2., 0.]],
            [[0., 0.], [0.9981286225843741, 0.5382381025446777], [1.4340199423597026, 0.4834232563367993], [2., 0.]],
            [[0., 0.], [0.5653892046038682, 0.4073890792400384], [1.438378203663224, 0.49043751642852734], [2., 0.]],
        ],
    );
    run(&mut s, "sketch.line", json!({"points": [[2, 0], [0.8311584959617915, 1.6351531949607012], [0, 0]]}));
    for points in [
        [
            [0.018020382547516034, -0.068254786598167],
            [1.6248540445980728, 1.1767727648945296],
            [1.6369631240464697, 0.855360052176139],
            [0.8382188186389596, 0.5714537745162848],
        ],
        [
            [1.709361529964554, 0.7758037478147091],
            [1.1322942223537364, 0.4915002155622924],
            [1.2518500900109588, 0.8855929012020352],
            [1.3400587344330395, -0.3374450960135187],
        ],
    ] {
        run(&mut s, "sketch.spline.control_point", json!({"points": points}));
    }
    run(&mut s, "sketch.finish", json!({}));
    let point = [1.1754326054183792, 0.7284500590092209];
    let ss = &s.model.state().sketches[0];
    let at = solidcraft_sketch::profile_at_point(&ss.profiles, point.into()).unwrap();
    let pieces = ss.profiles[at].outer_pieces(&ss.sketch).unwrap();
    assert_eq!(pieces.len(), 1, "{pieces:?}");
    assert_eq!(pieces[0].curve, "s4");
    let [a, b] = pieces[0].params;
    assert!((a.min(b) - 0.26782046188345).abs() < 1e-10 && (a.max(b) - 0.93622123687490).abs() < 1e-10, "{pieces:?}");
    run(&mut s, "solid.extrude", cut_at(point));
    // Integrate y dx along spline 4 between its two visits to the crossing
    // at t = 0.26782046188345 and t = 0.93622123687490.
    check_cut_and_reopen(&s, 3_600_000., 0.008_871_462_261);
}

#[test]
fn spline_spans_saved_by_0_69_0_keep_the_region_at_the_selected_point() {
    let _installed = crate::session();
    // Areas from the outlines at 4096 and 16384 subdivisions per curve,
    // extrapolated to zero chord error. The first sketch has a thin
    // neighbour between staggered spline cuts. In the second one the old
    // boundary consists of a circular arc and 88 chords of one spline.
    for (name, point, initial, area) in [
        ("spline-neighbour", [170.63952532600547, -7.771954791467547], 360_000_000., 35.878_845_131),
        ("spline-chords", [7.342664464059829, 4.482169812092268], 3_600_000., 2.325_577_711),
    ] {
        let path = format!("{}/src/tests/fixtures/{name}-0.69.0.sc", env!("CARGO_MANIFEST_DIR"));
        let bytes = std::fs::read(&path).unwrap();
        let (s, _) = Session::opened_container_at(&bytes, &path, solidcraft_kernel::Validation::default(), false).unwrap();
        let saved = extrude_kind(&s);
        assert!(matches!(saved, ProfileSel::Curves { .. }));
        let ss = &s.model.state().sketches[0];
        let (found, _) = solidcraft_doc::profile_selection_indices_lenient(ss, &saved).unwrap();
        let pick = solidcraft_doc::sketch::profile_at_point(&ss.profiles, cad_values::Vec2::new(point[0], point[1])).unwrap();
        assert_eq!(found, [pick]);
        check_cut_and_reopen(&s, initial, area);
    }
}

// The 0.69.0 release CLI saved these cuts on a 600 x 600 x 10 plate (#31524).
fn spline_plate_path(name: &str) -> String {
    format!("{}/src/tests/fixtures/spline-{name}-0.69.0.sc", env!("CARGO_MANIFEST_DIR"))
}

// Rebuild from the document, without the body that came with it.
fn saved_spline_plate(name: &str) -> Session {
    let _installed = crate::session();
    let path = spline_plate_path(name);
    let bytes = std::fs::read(&path).unwrap();
    Session::opened_container_at(&bytes, &path, solidcraft_kernel::Validation::default(), false).unwrap().0
}

fn check_spline_plate(s: &Session, depth: f64, area: f64, inside: &[[f64; 2]]) {
    assert_eq!(last_error(s), None);
    let ss = &s.model.state().sketches[0];
    let (indices, _) = solidcraft_doc::profile_selection_for_edit(ss, &extrude_kind(s)).unwrap();
    assert_eq!(indices.len(), inside.len());
    for &[x, y] in inside {
        let picked = solidcraft_sketch::profile_at_point(&ss.profiles, cad_values::Vec2::new(x, y)).unwrap();
        assert!(indices.contains(&picked), "{indices:?} missed ({x}, {y})");
    }
    let volumes = exact_volumes(s);
    assert_eq!(volumes.len(), 1);
    let removed = (3_600_000. - volumes[0]) / depth;
    // The smaller piece of the whole lens is only 1.76e-7 mm².
    assert!((removed - area).abs() < 2e-8, "removed {removed}, expected {area}");
}

fn check_saved_spline_plate(name: &str, area: f64, inside: &[[f64; 2]]) -> Session {
    let mut s = saved_spline_plate(name);
    check_spline_plate(&s, 2., area, inside);
    let saved = extrude_kind(&s);
    let ss = &s.model.state().sketches[0];
    let (indices, rebuilt) = solidcraft_doc::profile_selection_for_edit(ss, &saved).unwrap();
    assert!(rebuilt);
    assert_ne!(solidcraft_doc::profile_selection_indices(ss, &saved).ok().as_ref(), Some(&indices));
    assert!(!solidcraft_doc::profile_fallback_notes(&s.model.state().sketches[0], &saved).is_empty());
    let params = json!({"sketch":2, "profiles":saved.clone(), "exact_regions":true, "distance":3,"direction":"negative","operation":"cut"});
    assert!(s.execute("solid.extrude", &params).is_err());
    run(&mut s, "timeline.redefine", json!({"feature":3,"command":"solid.extrude","params":params}));
    assert_eq!(extrude_kind(&s), saved);
    check_spline_plate(&s, 3., area, inside);
    let bytes = s.design_container(solidcraft_io::DesignCompression::Fast, false, true).unwrap();
    for reuse in [true, false] {
        let (opened, _) = Session::opened_container_at(&bytes, "plate.sc", solidcraft_kernel::Validation::default(), reuse).unwrap();
        assert_eq!(extrude_kind(&opened), saved);
        assert_eq!(solidcraft_doc::profile_selection_for_edit(&opened.model.state().sketches[0], &saved).unwrap().0, indices);
        check_spline_plate(&opened, 3., area, inside);
    }
    run(&mut s, "edit.undo", json!({}));
    check_spline_plate(&s, 2., area, inside);
    s
}

const LEFT_SPLINE_PICK: [f64; 2] = [3.182220278, 2.122658871];
const RIGHT_SPLINE_PICK: [f64; 2] = [19.9, 0.08414];

fn check_plate_side(s: &Session, cut: [f64; 2], kept: [f64; 2]) {
    use solidcraft_kernel::PointClass;
    let body = &s.model.state().bodies[0].body;
    let at = |[x, y]: [f64; 2], z| body.classify_point([x, y, z].into()).unwrap();
    assert_eq!(at(cut, -1.), PointClass::Outside);
    assert_eq!(at(kept, -1.), PointClass::Inside);
    assert_eq!(at(cut, -3.), PointClass::Inside);
}

/// Open the ten plates from #31524 as a window does. The cut in the file is the reference:
/// on short-ends the original click lies on the other side of the spline.
#[test]
fn opening_a_spline_plate_keeps_the_saved_cut_after_the_background_rebuild() {
    for (name, cut, kept) in [
        ("twins", LEFT_SPLINE_PICK, RIGHT_SPLINE_PICK),                   // 1564
        ("circle-spans", [1.25, 0.50], [1.25, 0.43]),                     // 1968
        ("fit-crossing", [1.45, 0.36], [1.45, 0.1]),                      // 2032
        ("three-sides", [0.87, -0.296], [0.87, -0.31]),                   // 2362
        ("thin-strip", [0.63, 0.116], [0.63, 0.1]),                       // 2558
        ("whole-lens", [11.1, -0.314], [11.1, 0.2]),                      // 2999
        ("split-islands", [1., 0.], [1., -0.117]),                        // 3221
        ("fit-loop", [1., 0.], [1., 0.5]),                                // 4153
        ("triangle-island", [1., 0.], [1., 1.]),                          // 4214
        ("short-ends", [0.194783584, 0.125], [0.194783584, 0.123760522]), // 4665
    ] {
        let path = spline_plate_path(name);
        let mut s = crate::session();
        s.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
        // Use the file's model even if a previous test left a local copy.
        run(&mut s, "doc.open", json!({"path": path, "reuse_import": false}));
        assert!(s.recheck_waiting(), "{name}");
        let saved = exact_volumes(&s);
        assert_eq!(saved.len(), 1, "{name}");
        check_plate_side(&s, cut, kept);
        let said = s.settle_recheck(true).join(" ");
        assert!(!s.rechecking(), "{name}");
        let opened = exact_volumes(&s);
        assert_eq!(opened.len(), 1, "{name}");
        assert!((opened[0] - saved[0]).abs() < 1e-8, "{name}: {opened:?} vs {saved:?}");
        check_plate_side(&s, cut, kept);
        if s.model.result(3).unwrap().error.is_some() {
            assert!(
                said.contains("Extrude1 can't be rebuilt") && said.contains("Body1 came out differently") && said.contains("Undo"),
                "{name}: {said}"
            );
        }
    }
}

#[test]
fn a_saved_spline_cut_keeps_the_left_region_when_the_right_one_has_the_exact_span_count() {
    // Integrate y dx along the cubic arcs between crossings. The right
    // region has just one span of each of the same three splines.
    let mut s = check_saved_spline_plate("twins", 0.511_141_162_613, &[LEFT_SPLINE_PICK]);
    check_plate_side(&s, LEFT_SPLINE_PICK, RIGHT_SPLINE_PICK);
    // Neither half now has the original IDs. Do not silently cut the
    // neighbour on the right, even though its span count still matches.
    let x = LEFT_SPLINE_PICK[0];
    s.doc_mut().sketch_mut(2).unwrap().add_line([x, 2.].into(), [x, 2.2].into(), None, None, None).unwrap();
    check_saved_cut_stops_on_plate(&mut s);
    // Cut the other candidate too. A single remaining match on the
    // right is still not the saved profile.
    s.doc_mut().sketch_mut(2).unwrap().add_line([19.69, 0.25].into(), [19.69, 0.265].into(), None, None, None).unwrap();
    check_saved_cut_stops_on_plate(&mut s);
}

fn check_saved_cut_stops_on_plate(s: &mut Session) {
    s.refresh();
    let reopened = crate::session_new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
    for plate in [&*s, &reopened] {
        assert!(last_error(plate).is_some());
        assert!((exact_volumes(plate)[0] - 3_600_000.).abs() < 1e-6);
    }
}

#[test]
fn an_older_reader_must_not_take_the_new_right_spline_cut_for_the_saved_left_cut() {
    let mut s = saved_spline_plate("twins");
    let original = serde_json::to_value(extrude_kind(&s)).unwrap();
    assert_eq!(original, json!({"type":"curves","loops":[["s1","s3","s2"]]}));
    let mut params = cut_at(RIGHT_SPLINE_PICK);
    params["profiles"] = json!([{"curves":["s1","s3","s2"]}]);
    run(&mut s, "timeline.redefine", json!({"feature":3,"command":"solid.extrude","params":params}));

    // The old reader accepts these IDs without checking the sides. Its
    // strict sided-curve reader must see a field it does not understand.
    let saved = s.doc.to_json();
    let design: Value = serde_json::from_str(&saved).unwrap();
    let pick = &design["features"][2]["profiles"];
    assert_eq!(pick["loops"], original["loops"]);
    let sides = pick["sides"][0].as_array().unwrap();
    assert_eq!(sides.len(), 3);
    assert!(sides.iter().all(|side| side["spline"] == true));
    let reopened = crate::session_new(solidcraft_doc::format::read(&saved).unwrap());
    check_plate_side(&reopened, RIGHT_SPLINE_PICK, LEFT_SPLINE_PICK);
}

#[test]
fn a_new_spline_cut_can_still_take_the_right_region_by_point_index_or_curves() {
    let s = saved_spline_plate("twins");
    let ss = &s.model.state().sketches[0];
    let right = solidcraft_sketch::profile_at_point(&ss.profiles, RIGHT_SPLINE_PICK.into()).unwrap();
    for profiles in [json!([{"point":RIGHT_SPLINE_PICK}]), json!([right]), json!([{"curves":["s1","s3","s2"]}])] {
        let mut s = saved_spline_plate("twins");
        let mut params = cut_at(RIGHT_SPLINE_PICK);
        params["profiles"] = profiles;
        run(&mut s, "timeline.redefine", json!({"feature":3,"command":"solid.extrude","params":params}));
        let reopened = crate::session_new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
        for plate in [&s, &reopened] {
            check_spline_plate(plate, 2., 0.000_030_358_473, &[RIGHT_SPLINE_PICK]);
            check_plate_side(plate, RIGHT_SPLINE_PICK, LEFT_SPLINE_PICK);
        }
    }
}

fn move_control(s: &mut Session, near: [f64; 2], to: [f64; 2]) {
    run(s, "sketch.edit", json!({"sketch":"S"}));
    run(s, "sketch.move_points", json!({"moves":[{"near":near,"to":to}]}));
    run(s, "sketch.finish", json!({}));
}

#[test]
fn a_recovered_cut_accepts_the_same_sketch_by_name_or_id() {
    for sketch in [json!("S"), json!("2"), json!(2)] {
        let mut s = saved_spline_plate("twins");
        let saved = extrude_kind(&s);
        let params =
            json!({"sketch":sketch, "profiles":saved.clone(), "exact_regions":true, "distance":2.5,"direction":"negative","operation":"cut"});
        run(&mut s, "timeline.redefine", json!({"feature":3,"command":"solid.extrude","params":params}));
        assert_eq!(extrude_kind(&s), saved);
        check_spline_plate(&s, 2.5, 0.511_141_162_613, &[LEFT_SPLINE_PICK]);
        check_plate_side(&s, LEFT_SPLINE_PICK, RIGHT_SPLINE_PICK);
    }
}

fn cut_left_lens() -> Session {
    let mut s = plate_with_splines(300., &[[[0., 0.], [3.3333, 0.], [6.6667, 0.], [10., 0.]], [[0., 0.], [3.3333, 2.], [6.6667, -2.], [10., 0.]]]);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", cut_at([2., 0.3]));
    // Integrate 3t(1-t)(a-(a+2)t) times x' = 9.9999 + 0.0006t(1-t)
    // from 0 to a/(a+2), where a is the first control height.
    check_spline_plate(&s, 2., 1.875, &[[2., 0.3]]);
    s
}

#[test]
fn replacing_a_spline_keeps_the_cut_only_on_the_saved_side_of_its_partner() {
    for y in [-2., 2.] {
        let mut s = cut_left_lens();
        run(&mut s, "sketch.edit", json!({"sketch":"S"}));
        run(&mut s, "sketch.delete", json!({"entities":["s2"]}));
        run(&mut s, "sketch.spline.control_point", json!({"points":[[0,0],[3.3333,y],[6.6667,y],[10,0]]}));
        run(&mut s, "sketch.finish", json!({}));
        if y < 0. {
            check_saved_cut_stops_on_plate(&mut s);
        } else {
            // Integrate 6t(1-t) times the same x' over the whole curve.
            check_cut_and_reopen(&s, 3_600_000., 10.00002);
            check_plate_side(&s, [2., 0.3], [2., -0.3]);
        }
    }
}

fn cut_left_lens_then_add_divider(x: f64, top: f64) -> Session {
    let mut s = cut_left_lens();
    run(&mut s, "sketch.edit", json!({"sketch":"S"}));
    run(&mut s, "sketch.line", json!({"points":[[x,-3],[x,top]]}));
    run(&mut s, "sketch.finish", json!({}));
    s
}

#[test]
fn a_divided_lens_cannot_replace_the_missing_lens_on_the_other_side() {
    let mut s = cut_left_lens_then_add_divider(7., 3.);
    check_spline_plate(&s, 2., 1.875, &[[2., 0.3]]);
    move_control(&mut s, [3.3333, 2.], [3.3333, -2.]);
    let error = last_error(&s).expect("the left lens no longer exists");
    assert!(error.contains("no profile of S is bounded by exactly"), "{error}");
    check_saved_cut_stops_on_plate(&mut s);
}

#[test]
fn a_divided_lens_checks_the_saved_sides_even_without_the_optional_spline_flag() {
    let mut s = cut_left_lens_then_add_divider(7., 3.);
    let mut saved = extrude_kind(&s);
    let ProfileSel::Curves { sides, .. } = &mut saved else { panic!("{saved:?}") };
    assert_eq!(sides[0].len(), 2);
    for side in &mut sides[0] {
        side.spline = false;
    }
    let ss = &s.model.state().sketches[0];
    assert!(solidcraft_doc::profile_selection_indices_lenient(ss, &saved).is_ok());
    move_control(&mut s, [3.3333, 2.], [3.3333, -2.]);
    let ss = &s.model.state().sketches[0];
    assert!(solidcraft_doc::profile_selection_indices_lenient(ss, &saved).is_err());
}

#[test]
fn a_divided_lens_cannot_switch_ends_when_the_spline_is_mirrored() {
    for (x, both) in [(7., false), (2.7, false), (2.7, true)] {
        let mut s = cut_left_lens_then_add_divider(x, 3.);
        if both {
            run(&mut s, "sketch.edit", json!({"sketch":"S"}));
            run(&mut s, "sketch.line", json!({"points":[[7,-3],[7,3]]}));
            run(&mut s, "sketch.finish", json!({}));
        }
        assert_eq!(last_error(&s), None);
        let saved = s.doc.to_json();
        let mirror = json!({"sketch":"S","moves":[{"near":[3.3333,2],"to":[3.3333,-2]},{"near":[6.6667,-2],"to":[6.6667,2]}]});
        let err = s.execute("sketch.move_points", &mirror).unwrap_err();
        assert!(err.to_string().contains("reselect"), "{err}");
        assert_eq!(s.doc.to_json(), saved);
    }
}

#[test]
fn a_divided_lens_keeps_its_end_across_two_moves_in_one_edit() {
    let left = json!({"near":[3.3333,2],"to":[3.3333,-2]});
    let right = json!({"near":[6.6667,-2],"to":[6.6667,2]});
    // At height 0.8 the divider stops inside the lens when both controls are up.
    for (x, top) in [(7., 3.), (2.7, 3.), (2.7, 0.8)] {
        for (first, second) in [(&left, &right), (&right, &left)] {
            let mut s = cut_left_lens_then_add_divider(x, top);
            run(&mut s, "sketch.edit", json!({"sketch":"S"}));
            // Halfway through the edit the upper lens either vanishes or spans both ends.
            run(&mut s, "sketch.move_points", json!({"moves":[first]}));
            let saved = s.doc.to_json();
            let err = s.execute("sketch.move_points", &json!({"moves":[second]})).unwrap_err();
            assert!(err.to_string().contains("reselect"), "{err}");
            assert_eq!(s.doc.to_json(), saved);
        }
    }
}

#[test]
fn a_divided_lens_leaves_the_smaller_cut_on_the_other_side() {
    // At x = 4.4 the cut changes from two pieces to one and back.
    for x in [7., 4.4] {
        let mut s = cut_left_lens_then_add_divider(x, 3.);
        move_control(&mut s, [3.3333, 2.], [3.3333, 1.2]);
        let reopened = crate::session_new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
        for plate in [&s, &reopened] {
            // The crossing is now at t = 3/8. The original click is above the spline.
            check_spline_plate(plate, 2., 2_807_995_491. / 4_096_000_000., &[[2., 0.1]]);
            check_plate_side(plate, [2., 0.1], [2., 0.3]);
            check_plate_side(plate, [2., 0.1], [8., -0.2]);
        }
        if x < 5. {
            move_control(&mut s, [3.3333, 1.2], [3.3333, 2.]);
            check_spline_plate(&s, 2., 1.875, &[[2., 0.1], [4.5, 0.05]]);
        }
    }
}

#[test]
fn a_divided_lens_keeps_both_selected_pieces_beside_an_intact_lens() {
    let s = cut_left_lens_then_add_divider(2.7, 3.);
    let reopened = crate::session_new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
    for plate in [&s, &reopened] {
        let ss = &plate.model.state().sketches[0];
        assert!(solidcraft_doc::profile_selection_indices(ss, &extrude_kind(plate)).is_err());
        assert!(solidcraft_doc::profile_selection_for_edit(ss, &extrude_kind(plate)).unwrap().1);
        check_spline_plate(plate, 2., 1.875, &[[2., 0.1], [3., 0.1]]);
        for point in [[2., 0.1], [3., 0.1]] {
            check_plate_side(plate, point, [8., -0.2]);
        }
    }
}

// The first spline is y = 2x - x²/6. On the second, x = 18t - 6t².
// Integrate the difference in y against (18 - 12t) dt between crossings.
fn spline_pair_plate(b: f64, c: f64) -> Session {
    plate_with_splines(300., &[[[0., 0.], [4., 8.], [8., 8.], [12., 0.]], [[0., 0.], [6., b], [10., c], [12., 0.]]])
}

#[test]
fn moving_a_spline_control_keeps_the_cut_above_both_curves() {
    for hole in [false, true] {
        let mut s = spline_pair_plate(12., 0.);
        run(&mut s, "sketch.line", json!({"points":[[12,0],[6,18],[0,0]]}));
        if hole {
            run(&mut s, "sketch.circle.center", json!({"center":[6,10],"radius":0.5}));
        }
        let before = if hole { 60. - std::f64::consts::PI / 4. } else { 60. };
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", cut_at([6., 12.]));
        check_spline_plate(&s, 2., before, &[[6., 12.]]);
        move_control(&mut s, [10., 0.], [10., 3.]);
        // The second spline rises above the first by 6t²(1-t)(1/2-t) up to t = 1/2.
        let area = before - 51. / 160.;
        check_cut_and_reopen(&s, 3_600_000., area);
        check_plate_side(&s, [6., 12.], [4.125, 5.45]);
        if hole {
            assert_eq!(block_warning(&s), None);
            check_plate_side(&s, [6., 12.], [6., 10.]);
        }
        run(&mut s, "edit.undo", json!({}));
        check_spline_plate(&s, 2., before, &[[6., 12.]]);
        run(&mut s, "edit.redo", json!({}));
        check_spline_plate(&s, 2., area, &[[6., 12.]]);
        if hole {
            for separate_tangents in [false, true] {
                let mut opened = crate::session_new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
                if separate_tangents {
                    move_control(&mut opened, [6., 12.], [6., 12.1]);
                    assert_eq!(last_error(&opened), None);
                    check_plate_side(&opened, [6., 12.], [4.125, 5.45]);
                    check_plate_side(&opened, [6., 12.], [6., 10.]);
                }
                assert_eq!(block_warning(&opened), None);
                run(&mut opened, "sketch.edit", json!({"sketch":"S"}));
                run(&mut opened, "sketch.delete", json!({"entities":["c1"]}));
                run(&mut opened, "sketch.finish", json!({}));
                assert!(last_error(&opened).is_some());
            }
        }
    }
}

#[test]
fn moving_a_control_keeps_the_same_profile_for_each_extrude_operation() {
    use solidcraft_kernel::PointClass;
    for (operation, direction) in [("join", "positive"), ("new", "positive"), ("intersect", "negative")] {
        let mut s = spline_pair_plate(12., 0.);
        run(&mut s, "sketch.line", json!({"points":[[12,0],[6,18],[0,0]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch":"S","profiles":[{"point":[6,12]}],"distance":2,"operation":operation,"direction":direction}));
        move_control(&mut s, [10., 0.], [10., 3.]);
        // As for Cut above, the two splines exchange places at t = 1/2.
        let volume = 2. * (60. - 51. / 160.);
        let reopened = crate::session_new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
        for model in [&s, &reopened] {
            assert_eq!(last_error(model), None);
            let volumes = exact_volumes(model);
            assert_eq!(volumes.len(), if operation == "new" { 2 } else { 1 });
            let expected = if operation == "intersect" { volume } else { 3_600_000. + volume };
            assert!((volumes.iter().sum::<f64>() - expected).abs() < 1e-6, "{operation}: {volumes:?}");
            let z = if operation == "intersect" { -1. } else { 1. };
            let inside = |x, y| model.model.state().bodies.iter().any(|b| b.body.classify_point([x, y, z].into()).unwrap() == PointClass::Inside);
            assert!(inside(6., 12.));
            assert!(!inside(4.125, 5.45));
        }
    }
}

#[test]
fn moving_both_controls_together_keeps_the_right_spline_lens() {
    let mut s = spline_pair_plate(12., 3.);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", cut_at([8.90625, 4.54]));
    check_spline_plate(&s, 2., 99. / 160., &[[8.90625, 4.54]]);
    run(&mut s, "sketch.edit", json!({"sketch":"S"}));
    let moved = run(&mut s, "sketch.move_points", json!({"moves":[{"near":[10,3],"to":[10,3.5625]},{"near":[6,12],"to":[6,11.8125]}]}));
    assert_eq!(moved["moved"][0]["reached"], true);
    assert_eq!(moved["moved"][1]["reached"], true);
    run(&mut s, "sketch.finish", json!({}));
    // The difference is 6t(1-t)(t-1/8)(3/4-t). The integral over [3/4,1]
    // gives the right lens. The left one has the same two curve sides.
    let right = [11.15625, 1.53];
    check_spline_plate(&s, 2., 1563. / 20480., &[right]);
    check_plate_side(&s, right, [1.1015625, 1.996]);
    run(&mut s, "edit.undo", json!({}));
    check_spline_plate(&s, 2., 99. / 160., &[[8.90625, 4.54]]);
    run(&mut s, "edit.redo", json!({}));
    check_spline_plate(&s, 2., 1563. / 20480., &[right]);
}

#[test]
fn moving_a_control_on_each_spline_keeps_the_cut_above_the_crossing() {
    let mut s = plate_with_splines(300., &[[[0., 0.], [4., 8.], [8., 8.], [12., 0.]], [[0., 0.], [4., 6.], [8., 4.], [12., 0.]]]);
    run(&mut s, "sketch.line", json!({"points":[[12,0],[6,18],[0,0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", cut_at([6., 12.]));
    run(&mut s, "sketch.edit", json!({"sketch":"S"}));
    run(&mut s, "sketch.move_points", json!({"moves":[{"near":[4,8],"to":[4,5]},{"near":[8,4],"to":[8,9]}]}));
    run(&mut s, "sketch.finish", json!({}));
    // x = 12t. The second spline is now higher by 3t(1-t).
    // The area below it is 12 * (6 + 9) / 4, inside a triangle of area 108.
    check_spline_plate(&s, 2., 63., &[[6., 12.]]);
    check_plate_side(&s, [6., 12.], [6., 5.25]);
}

fn plate_with_right_lens_cut() -> Session {
    cut_right_lens(plate_with_splines(300., &[]))
}

fn cut_right_lens(mut s: Session) -> Session {
    add_lens_pair(&mut s, 0);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", cut_at([9., 4.2]));
    s
}

fn add_lens_pair(s: &mut Session, x: i32) {
    run(s, "sketch.spline.control_point", json!({"points":[[x,0],[x+4,8],[x+8,8],[x+12,0]]}));
    run(s, "sketch.spline.control_point", json!({"points":[[x,0],[x+4,9],[x+8,6],[x+12,0]]}));
}

#[test]
fn mirroring_the_spline_cannot_transfer_the_cut_to_the_other_end() {
    // At the other end the reflected lens has exactly the old span counts,
    // sides and area. The volume alone cannot tell the two cuts apart.
    check_mirror_refused(plate_with_right_lens_cut(), vec![]);
}

#[test]
fn moving_an_independent_line_with_the_spline_still_checks_the_end_of_the_lens() {
    for construction in [true, false] {
        let mut s = plate_with_splines(300., &[]);
        // The first point that moves is not on either spline.
        run(&mut s, "sketch.line", json!({"points":[[20,20],[30,20]],"construction":construction}));
        check_mirror_refused(cut_right_lens(s), vec![json!({"near":[20,20],"to":[20,22]})]);
    }
}

#[test]
fn moving_an_independent_circle_with_the_spline_still_checks_the_end_of_the_lens() {
    let mut s = plate_with_splines(300., &[]);
    run(&mut s, "sketch.circle.center", json!({"center":[25,20],"radius":2}));
    check_mirror_refused(cut_right_lens(s), vec![json!({"near":[25,20],"to":[25,22]})]);
}

#[test]
fn moving_an_independent_spline_cannot_switch_the_cut_to_the_other_end() {
    for first in [true, false] {
        let mut s = plate_with_splines(300., &[]);
        let other = |s: &mut Session| run(s, "sketch.spline.control_point", json!({"points":[[20,18],[25,20],[30,25],[35,18]]}));
        if first {
            other(&mut s);
        }
        add_lens_pair(&mut s, 0);
        if !first {
            other(&mut s);
        }
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", cut_at([9., 4.2]));
        check_mirror_refused(s, vec![json!({"near":[25,20],"to":[25,22]})]);
    }
}

fn plate_with_two_lens_cuts() -> Session {
    let mut s = plate_with_splines(300., &[]);
    add_lens_pair(&mut s, 0);
    add_lens_pair(&mut s, 20);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", cut_at([29., 4.2]));
    run(&mut s, "solid.extrude", cut_at([9., 4.2]));
    s
}

#[test]
fn moving_two_spline_pairs_rolls_back_both_cuts_if_the_second_switches_ends() {
    check_mirror_refused(plate_with_two_lens_cuts(), vec![json!({"near":[28,6],"to":[28,4]})]);
}

#[test]
fn an_offset_hole_cannot_hide_a_switch_of_ends_when_two_spline_pairs_move() {
    let mut s = plate_with_splines(300., &[]);
    add_lens_pair(&mut s, 20);
    run(&mut s, "sketch.circle.center", json!({"center":[9,4],"radius":0.02,"id":"hole"}));
    run(&mut s, "sketch.offset", json!({"curves":["hole"],"distance":0.03,"side":[9,5],"chain":false}));
    let s = cut_right_lens(s);
    check_spline_plate(&s, 2., 32. / 9. - std::f64::consts::PI * 0.05 * 0.05, &[[9., 4.2]]);
    check_mirror_refused(s, vec![json!({"near":[28,6],"to":[28,4]})]);
}

#[test]
fn moving_two_spline_pairs_keeps_each_cut_on_its_own_lens() {
    let mut s = plate_with_two_lens_cuts();
    run(&mut s, "sketch.edit", json!({"sketch":"S"}));
    let moved = run(&mut s, "sketch.move_points", json!({"moves":[{"near":[8,6],"to":[8,4]},{"near":[28,6],"to":[28,4]}]}));
    assert_eq!(moved["moved"][0]["reached"], true);
    assert_eq!(moved["moved"][1]["reached"], true);
    run(&mut s, "sketch.finish", json!({}));
    let reopened = crate::session_new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
    for model in [&s, &reopened] {
        // Each right lens has area 36 times the integral of t(1-t)(5t-1) from 1/5 to 1.
        check_spline_plate(model, 2., 2. * 1152. / 125., &[[9., 4.2]]);
        check_plate_side(model, [9., 4.2], [1.2, 2.2]);
        check_plate_side(model, [29., 4.2], [21.2, 2.2]);
    }
}

#[test]
fn a_lens_can_return_to_its_original_end_while_another_spline_pair_moves() {
    let mut s = plate_with_two_lens_cuts();
    let saved = extrude_kind(&s);
    run(&mut s, "sketch.edit", json!({"sketch":"S"}));
    run(&mut s, "sketch.move_points", json!({"moves":[{"near":[8,6],"to":[8,4]}]}));
    assert_ne!(extrude_kind(&s), saved);
    run(&mut s, "sketch.move_points", json!({"moves":[{"near":[8,4],"to":[8,9]}]}));
    // At the end of the edit, only the other pair differs from the original sketch.
    run(&mut s, "sketch.move_points", json!({"moves":[{"near":[8,9],"to":[8,6]},{"near":[28,6],"to":[28,4]}]}));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(extrude_kind(&s), saved);
    check_spline_plate(&s, 2., 32. / 9. + 1152. / 125., &[[9., 4.2]]);
    check_plate_side(&s, [9., 4.2], [3., 4.2]);
    check_plate_side(&s, [29., 4.2], [21.2, 2.2]);
}

#[test]
fn moving_an_independent_line_can_change_another_profile_without_losing_the_cut() {
    check_cut_after_independent_move([20, 20], [20, 22]);
}

#[test]
fn moving_an_independent_circle_can_change_another_profile_without_losing_the_cut() {
    check_cut_after_independent_move([25, 20], [25, 21]);
}

fn check_cut_after_independent_move(near: [i32; 2], to: [i32; 2]) {
    let mut s = spline_pair_plate(12., 3.);
    run(&mut s, "sketch.line", json!({"points":[[20,20],[30,20]]}));
    run(&mut s, "sketch.circle.center", json!({"center":[25,20],"radius":2}));
    run(&mut s, "sketch.finish", json!({}));
    let click = [8.90625, 4.54];
    run(&mut s, "solid.extrude", cut_at(click));
    run(&mut s, "sketch.edit", json!({"sketch":"S"}));
    // The line divides the distant circle before and after the move.
    let moved = run(&mut s, "sketch.move_points", json!({"moves":[{"near":[10,3],"to":[10,3.5]},{"near":near,"to":to}]}));
    assert_eq!(moved["moved"][0]["reached"], true);
    assert_eq!(moved["moved"][1]["reached"], true);
    run(&mut s, "sketch.finish", json!({}));
    // The crossing moves from t = 1/2 to 3/4, past the original click.
    let right = [11.15625, 1.53];
    check_spline_plate(&s, 2., 57. / 640., &[right]);
    check_plate_side(&s, right, click);
}

#[test]
fn returning_a_spline_keeps_the_cut_when_an_independent_line_changes_its_index() {
    let mut s = plate_with_splines(300., &[]);
    run(&mut s, "sketch.line", json!({"points":[[20,20],[30,20]]}));
    run(&mut s, "sketch.circle.center", json!({"center":[25,20],"radius":0.5}));
    let mut s = cut_right_lens(s);
    let saved = extrude_kind(&s);
    let right = |s: &Session| solidcraft_sketch::profile_at_point(&s.model.state().sketches[0].profiles, [9., 4.2].into()).unwrap();
    let original = right(&s);
    run(&mut s, "sketch.edit", json!({"sketch":"S"}));
    run(&mut s, "sketch.move_points", json!({"moves":[{"near":[8,6],"to":[8,4]}]}));
    assert_ne!(extrude_kind(&s), saved);
    run(&mut s, "sketch.move_points", json!({"moves":[{"near":[8,4],"to":[8,9]}]}));
    // The lens returns. The line no longer divides the earlier circle,
    // so one fewer profile precedes the lens.
    run(&mut s, "sketch.move_points", json!({"moves":[{"near":[8,9],"to":[8,6]},{"near":[20,20],"to":[20,22]}]}));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(right(&s) + 1, original);
    assert_eq!(extrude_kind(&s), saved);
    check_spline_plate(&s, 2., 32. / 9., &[[9., 4.2]]);
    check_plate_side(&s, [9., 4.2], [3., 4.2]);
}

#[test]
fn an_incomplete_hole_boundary_cannot_hide_a_switch_to_the_other_end() {
    let mut s = plate_with_splines(300., &[]);
    // One side of the small hole in the right lens extends past the corner.
    run(&mut s, "sketch.line", json!({"points":[[8.94,4],[9.09,4]]}));
    run(&mut s, "sketch.line", json!({"points":[[9.02,4],[9.02,4.12],[8.94,4.12],[8.94,4]]}));
    let s = cut_right_lens(s);
    check_spline_plate(&s, 2., 32. / 9. - 0.08 * 0.12, &[[9., 4.2]]);
    check_mirror_refused(s, vec![]);
}

fn check_mirror_refused(mut s: Session, mut moves: Vec<Value>) {
    let saved = s.doc.to_json();
    moves.extend([json!({"near":[4,9],"to":[4,6]}), json!({"near":[8,6],"to":[8,9]})]);
    let mirror = json!({"sketch":"S","moves":moves});
    let err = s.execute("sketch.move_points", &mirror).unwrap_err();
    assert!(err.to_string().contains("reselect"), "{err}");
    assert_eq!(s.doc.to_json(), saved);
    check_plate_side(&s, [9., 4.2], [3., 4.2]);
}

#[test]
fn a_lens_that_disappears_during_an_edit_must_return_at_its_original_end() {
    let mut s = plate_with_right_lens_cut();
    run(&mut s, "sketch.edit", json!({"sketch":"S"}));
    run(&mut s, "sketch.move_points", json!({"moves":[{"near":[8,8],"to":[8,5]},{"near":[8,6],"to":[8,9]}]}));
    // Both moves change both splines, but the first spline returns to
    // its original position. Mirroring the second must still fail.
    let saved = s.doc.to_json();
    let mirror = json!({"moves":[{"near":[8,5],"to":[8,8]},{"near":[4,9],"to":[4,6]}]});
    let err = s.execute("sketch.move_points", &mirror).unwrap_err();
    assert!(err.to_string().contains("reselect"), "{err}");
    assert_eq!(s.doc.to_json(), saved);
    run(&mut s, "sketch.move_points", json!({"moves":[{"near":[8,5],"to":[8,8]},{"near":[8,9],"to":[8,4]}]}));
    run(&mut s, "sketch.finish", json!({}));
    // The right lens has area 36 times the integral of t(1-t)(5t-1)
    // from the new crossing at t = 1/5 to 1.
    check_spline_plate(&s, 2., 1152. / 125., &[[9., 4.2]]);
    check_plate_side(&s, [9., 4.2], [1.2, 2.2]);
}

#[test]
fn merging_then_splitting_the_lens_in_one_edit_cannot_switch_ends() {
    let mut s = plate_with_right_lens_cut();
    run(&mut s, "sketch.edit", json!({"sketch":"S"}));
    run(&mut s, "sketch.move_points", json!({"moves":[{"near":[4,9],"to":[4,6]}]}));
    assert!(matches!(extrude_kind(&s), ProfileSel::WholeBoundaries { .. }));
    run(&mut s, "sketch.move_points", json!({"moves":[{"near":[8,6],"to":[8,9]}]}));
    run(&mut s, "sketch.finish", json!({}));
    // Neither end alone is the whole lens. The left one has the original
    // curve sides but is at the wrong end.
    check_saved_cut_stops_on_plate(&mut s);
    run(&mut s, "edit.undo", json!({}));
    check_plate_side(&s, [9., 4.2], [3., 4.2]);
}

#[test]
fn an_independent_line_cannot_move_a_cut_to_the_other_end_of_a_lens() {
    for (existing, construction) in [(false, false), (false, true), (true, true)] {
        let merged = || {
            let mut s = plate_with_splines(300., &[]);
            if existing {
                run(&mut s, "sketch.line", json!({"points":[[20,20],[30,20]],"ids":["guide"]}));
            }
            let mut s = cut_right_lens(s);
            run(&mut s, "sketch.edit", json!({"sketch":"S"}));
            run(&mut s, "sketch.move_points", json!({"moves":[{"near":[4,9],"to":[4,6]}]}));
            if existing {
                run(&mut s, "sketch.construction", json!({"curves":["guide"],"value":true}));
            } else {
                run(&mut s, "sketch.line", json!({"points":[[20,20],[30,20]],"construction":construction}));
            }
            s
        };
        let mut s = merged();
        run(&mut s, "sketch.move_points", json!({"moves":[{"near":[8,6],"to":[8,9]}]}));
        run(&mut s, "sketch.finish", json!({}));
        check_saved_cut_stops_on_plate(&mut s);
        run(&mut s, "edit.undo", json!({}));
        check_plate_side(&s, [9., 4.2], [3., 4.2]);

        // The original right lens and its wider version are both valid.
        for (height, area, kept) in [(6, 32. / 9., [3., 4.2]), (4, 1152. / 125., [1.2, 2.2])] {
            let mut s = merged();
            let mut moves = vec![json!({"near":[4,6],"to":[4,9]})];
            if height != 6 {
                moves.push(json!({"near":[8,6],"to":[8,height]}));
            }
            run(&mut s, "sketch.move_points", json!({"moves":moves}));
            run(&mut s, "sketch.finish", json!({}));
            let reopened = crate::session_new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
            for plate in [&s, &reopened] {
                check_spline_plate(plate, 2., area, &[[9., 4.2]]);
                check_plate_side(plate, [9., 4.2], kept);
            }
        }
    }
}

#[test]
fn a_lens_with_a_hole_can_return_after_a_guide_is_added() {
    let mut s = plate_with_splines(300., &[]);
    run(&mut s, "sketch.circle.center", json!({"center":[9,4],"radius":0.02}));
    let mut s = cut_right_lens(s);
    let saved = extrude_kind(&s);
    run(&mut s, "sketch.edit", json!({"sketch":"S"}));
    run(&mut s, "sketch.move_points", json!({"moves":[{"near":[4,9],"to":[4,6]}]}));
    run(&mut s, "sketch.line", json!({"points":[[20,20],[30,20]],"construction":true}));
    run(&mut s, "sketch.move_points", json!({"moves":[{"near":[4,6],"to":[4,9]}]}));
    run(&mut s, "sketch.finish", json!({}));
    let reopened = crate::session_new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
    for plate in [&s, &reopened] {
        assert_eq!(extrude_kind(plate), saved);
        check_spline_plate(plate, 2., 32. / 9. - std::f64::consts::PI * 0.02 * 0.02, &[[9., 4.2]]);
        check_plate_side(plate, [9., 4.2], [9., 4.]);
    }
}

#[test]
fn a_new_guide_cannot_hide_a_switch_after_the_picked_lens_disappears() {
    let mut disc = plate_with_splines(300., &[]);
    run(&mut disc, "sketch.circle.center", json!({"center":[9,4],"radius":0.02}));
    let mut partial = plate_with_splines(300., &[]);
    run(&mut partial, "sketch.line", json!({"points":[[8.94,4],[9.09,4]]}));
    run(&mut partial, "sketch.line", json!({"points":[[9.02,4],[9.02,4.12],[8.94,4.12],[8.94,4]]}));
    for mut s in [plate_with_right_lens_cut(), cut_right_lens(disc), cut_right_lens(partial)] {
        run(&mut s, "sketch.edit", json!({"sketch":"S"}));
        run(&mut s, "sketch.move_points", json!({"moves":[{"near":[8,8],"to":[8,5]},{"near":[8,6],"to":[8,9]}]}));
        run(&mut s, "sketch.line", json!({"points":[[20,20],[30,20]],"construction":true}));
        let saved = s.doc.to_json();
        let mirror = json!({"moves":[{"near":[8,5],"to":[8,8]},{"near":[4,9],"to":[4,6]}]});
        let err = s.execute("sketch.move_points", &mirror).unwrap_err();
        assert!(err.to_string().contains("reselect"), "{err}");
        assert_eq!(s.doc.to_json(), saved);
    }
}

#[test]
fn a_lens_can_move_off_its_old_position_with_both_splines() {
    let mut s = plate_with_right_lens_cut();
    run(&mut s, "sketch.edit", json!({"sketch":"S"}));
    run(&mut s, "sketch.move_points", json!({"moves":[{"near":[8,8],"to":[8,11]},{"near":[8,6],"to":[8,9]}]}));
    run(&mut s, "sketch.finish", json!({}));
    // Both curves rise by 9t²(1-t). The integral of 3t(1-t)(3t-1)
    // against 12 dt on [1/3,1] stays the same.
    check_spline_plate(&s, 2., 32. / 9., &[[9., 5.5]]);
    check_plate_side(&s, [9., 5.5], [9., 4.2]);
}

#[test]
fn separate_spline_edits_keep_the_cut_above_the_splines_after_reopening() {
    let control = [4.805873415815787, 4.486777414025189];
    let moved = [control[0], control[1] - 0.02];
    let mut s = plate_with_splines(
        300.,
        &[
            [[0., 0.], control, [13.974965145981933, -2.7780077621920203], [20., 0.]],
            [[20., 0.], [13.972011046042896, -2.7290889421706392], [4.206972999981764, 3.9276422420143695], [0., 0.]],
        ],
    );
    run(&mut s, "sketch.line", json!({"points":[[20,0],[6.199375149680922,16.74050714426042],[0,0]]}));
    run(&mut s, "sketch.finish", json!({}));
    let cut = [8., 10.];
    run(&mut s, "solid.extrude", cut_at(cut));
    // Subtract the integral of the upper spline from the triangle. The
    // crossing at x = 18.16520063 becomes two at 0.06191317 and 18.10509965.
    let original = 159.199_930_876_38;
    let changed = 159.301_510_970_97;
    check_spline_plate(&s, 2., original, &[cut]);
    move_control(&mut s, control, moved);
    check_spline_plate(&s, 2., changed, &[cut]);
    let bytes = s.design_container(solidcraft_io::DesignCompression::Fast, false, true).unwrap();
    for reuse in [false, true] {
        let (mut opened, _) = Session::opened_container_at(&bytes, "plate.sc", solidcraft_kernel::Validation::default(), reuse).unwrap();
        check_spline_plate(&opened, 2., changed, &[cut]);
        check_plate_side(&opened, cut, [19., -0.363]);
        move_control(&mut opened, moved, control);
        check_spline_plate(&opened, 2., original, &[cut]);
        check_plate_side(&opened, cut, [19., -0.363]);
    }
}

#[test]
fn moving_a_spline_cannot_replace_the_cut_with_a_lens_that_lost_both_lines() {
    let control = [0.6549252410036385, 0.6441024294989566];
    let mut s = plate_with_splines(
        300.,
        &[
            [[0., 0.], control, [1.287853033280527, -0.02585276020199965], [2., 0.]],
            [[0., 0.], [0.6563251325249759, 0.6418741468072308], [1.2857142031448823, -0.029932488794842213], [2., 0.]],
        ],
    );
    run(&mut s, "sketch.line", json!({"points":[[2,0],[1.2165437416887803,2.9608721139325995],[0,0]]}));
    run(
        &mut s,
        "sketch.spline.fit_point",
        json!({"points":[[1.018611542595389,0.1359943709824581],[0.47039022868201963,1.014849671389136],[1.2428322391175446,0.7267293643330259]]}),
    );
    run(&mut s, "sketch.finish", json!({}));
    let cut = [1.305281427713608, 0.7870231814024341];
    run(&mut s, "solid.extrude", cut_at(cut));
    let saved = s.doc.to_json();
    run(&mut s, "sketch.edit", json!({"sketch":"S"}));
    let halfway = json!({"moves":[{"near":control,"to":[0.6581600391464579,0.6414526887298666]}]});
    let err = s.execute("sketch.move_points", &halfway).unwrap_err();
    assert!(err.to_string().contains("reselect"), "{err}");
    run(&mut s, "sketch.cancel", json!({}));
    assert_eq!(s.doc.to_json(), saved);
    // At the full move, the two lines and both splines bound the face.
    // Integrate the upper curve on each side of x = 0.7384913925.
    move_control(&mut s, control, [0.6613948372892775, 0.6388029479607767]);
    check_spline_plate(&s, 2., 2.658_034_898_36, &[cut]);
}

#[test]
fn a_point_in_one_of_two_equal_spline_lenses_keeps_its_side_after_a_move() {
    let mut s = plate_with_splines(
        300.,
        &[
            [[0., 0.], [4., 7.], [8., 9.], [12., 0.]],
            [[0., 0.], [4., 9.], [8., 7.], [12., 0.]],
            // Outside the triangle but inside both control boxes.
            [[0.5, 8.5], [1., 8.6], [1.5, 8.6], [2., 8.5]],
        ],
    );
    run(&mut s, "sketch.line", json!({"points":[[12., 0.], [6., 18.], [0., 0.]]}));
    run(&mut s, "sketch.finish", json!({}));
    let click = [9., 4.5];
    run(&mut s, "solid.extrude", cut_at(click));
    check_spline_plate(&s, 2., 2.25, &[click]);
    move_control(&mut s, [8., 9.], [8., 7.25]);
    // The right lens now starts at t = 8/9. Integrate the difference
    // 3t(1-t)(2.25t-2) with x = 12t. The click is above both splines.
    let inside = [11.4, 1.021546875];
    let reopened = crate::session_new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
    for model in [&s, &reopened] {
        check_spline_plate(model, 2., 17. / 972., &[inside]);
        check_plate_side(model, inside, click);
    }
}

#[test]
fn moving_a_spline_past_the_pick_keeps_both_sides_of_the_arc_separate() {
    let start = [0.8030528431233049, -0.013585688562510072];
    let end = [0.807137922911645, -0.020509798924115065];
    let middle = [0, 1].map(|i| start[i] + (end[i] - start[i]) / 4.);
    let click = [0.2454829771887801, -0.009953558471027777];
    let narrow = [0.34, -0.017975];
    let wide = [0.38, 0.31];
    // Integrate y dx along the splines and the circle. After the move the
    // splines cross at x = 0.31998490453 and meet the arc at x = 0.36086524073
    // and 0.36123060783. The original click has crossed the moving boundary.
    for (pick, before, after, cut, kept) in
        [(click, 0.000_345_836_401, 0.000_005_380_821, narrow, wide), (wide, 0.256_994_808_691, 0.257_335_264_271, wide, narrow)]
    {
        let mut s = plate_with_splines(
            300.,
            &[
                [[0., 0.], [0.705332127145512, -0.01193249322829475], [0.9912505958777683, -0.1793290242282811], [2., 0.]],
                [[0., 0.], start, [0.9947293118381093, -0.1770903063555742], [2., 0.]],
            ],
        );
        run(&mut s, "sketch.line", json!({"points":[[2., 0.], [0.8826841817389973, 1.4084935582557698], [0., 0.]]}));
        run(&mut s, "sketch.line", json!({"points":[[0.7912170817954028, -0.5709683889711475], [0.32047768789793096, 0.43926739239745505]]}));
        run(&mut s, "sketch.circle.center", json!({"center":[0.05230244440731546, 0.4613778419678896], "radius":0.5716749014202372}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", cut_at(pick));
        check_spline_plate(&s, 2., before, &[cut]);
        run(&mut s, "sketch.edit", json!({"sketch":"S"}));
        for (near, to) in [(start, middle), (middle, end)] {
            run(&mut s, "sketch.move_points", json!({"moves":[{"near":near, "to":to}]}));
        }
        run(&mut s, "sketch.finish", json!({}));
        let reopened = crate::session_new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
        for model in [&s, &reopened] {
            check_spline_plate(model, 2., after, &[cut]);
            check_plate_side(model, cut, kept);
        }
    }
}

#[test]
fn moving_a_control_can_add_a_second_lens_on_the_same_sides() {
    let cut = [10.125, 3.08];
    for direct in [false, true] {
        let mut s = spline_pair_plate(12., 25. / 8.);
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", cut_at(cut));
        if direct {
            run(&mut s, "sketch.move_points", json!({"sketch":"S","moves":[{"near":[6,12],"to":[6,11.875]}]}));
        } else {
            move_control(&mut s, [6., 12.], [6., 95. / 8.]);
        }
        // 6t(1-t)(t-1/8)(1/2-t). The cut is on [1/2,1], not [0,1/8].
        check_spline_plate(&s, 2., 33. / 64., &[cut]);
        check_plate_side(&s, cut, [1.1015625, 1.996]);
        let bytes = s.design_container(solidcraft_io::DesignCompression::Fast, false, true).unwrap();
        for reuse in [true, false] {
            let (opened, _) = Session::opened_container_at(&bytes, "plate.sc", solidcraft_kernel::Validation::default(), reuse).unwrap();
            check_spline_plate(&opened, 2., 33. / 64., &[cut]);
            check_plate_side(&opened, cut, [1.1015625, 1.996]);
        }
    }
}

#[test]
fn returning_a_spline_to_its_original_shape_can_also_move_a_guide() {
    let mut s = spline_pair_plate(12., 3.);
    run(&mut s, "sketch.line", json!({"points":[[20,20],[30,20]],"construction":true}));
    run(&mut s, "sketch.finish", json!({}));
    let click = [8.90625, 4.54];
    run(&mut s, "solid.extrude", cut_at(click));
    let saved = extrude_kind(&s);
    run(&mut s, "sketch.edit", json!({"sketch":"S"}));
    run(&mut s, "sketch.move_points", json!({"moves":[{"near":[10,3],"to":[10,3.25]}]}));
    assert_ne!(extrude_kind(&s), saved);
    run(&mut s, "sketch.move_points", json!({"moves":[{"near":[10,3.25],"to":[10,4.1]}]}));
    let moved = run(&mut s, "sketch.move_points", json!({"moves":[{"near":[10,4.1],"to":[10,3]},{"near":[20,20],"to":[20,22]}]}));
    assert_eq!(moved["moved"][1]["reached"], true);
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(extrude_kind(&s), saved);
    check_spline_plate(&s, 2., 99. / 160., &[click]);
}

#[test]
fn the_spline_crossing_can_move_past_the_pick_point() {
    for path in [&[3., 3.5][..], &[3., 4.1, 3.5], &[3., 3.25, 4.1, 3.5], &[3., 3.25, 4.1, 3.]] {
        let mut s = spline_pair_plate(12., 3.);
        run(&mut s, "sketch.finish", json!({}));
        let click = [8.90625, 4.54];
        run(&mut s, "solid.extrude", cut_at(click));
        // The crossing in 6t²(1-t)(r-t) moves from r = 1/2 to 3/4.
        check_spline_plate(&s, 2., 99. / 160., &[click]);
        let saved = extrude_kind(&s);
        run(&mut s, "sketch.edit", json!({"sketch":"S"}));
        // The right lens disappears at 4.1. A previous frame can already
        // have changed the span counts that name it.
        for pair in path.windows(2) {
            run(&mut s, "sketch.move_points", json!({"moves":[{"near":[10,pair[0]],"to":[10,pair[1]]}]}));
        }
        run(&mut s, "sketch.finish", json!({}));
        if path.last() == Some(&3.) {
            assert_eq!(extrude_kind(&s), saved);
            check_spline_plate(&s, 2., 99. / 160., &[click]);
        } else {
            check_spline_plate(&s, 2., 57. / 640., &[[11.15625, 1.53]]);
            check_plate_side(&s, [11.15625, 1.53], click);
        }
    }
}

#[test]
fn moving_a_spline_control_starts_from_the_cut_rebuilt_from_the_old_file() {
    let mut s = saved_spline_plate("twins");
    let saved = extrude_kind(&s);
    check_plate_side(&s, LEFT_SPLINE_PICK, RIGHT_SPLINE_PICK);
    let [x, y] = [12.566252359943908, 6.27652967870101];
    move_control(&mut s, [x, y], [x, y + 1e-8]);
    let reopened = crate::session_new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
    for plate in [&s, &reopened] {
        assert_eq!(last_error(plate), None);
        assert_eq!(extrude_kind(plate), saved);
        check_plate_side(plate, LEFT_SPLINE_PICK, RIGHT_SPLINE_PICK);
    }
}

#[test]
fn a_spline_hole_can_split_at_the_end_but_cannot_disappear() {
    for circle in [false, true] {
        let near = [1.23346164173147, -0.3012868597748559];
        let mut s = plate_with_splines(
            300.,
            &[
                [[0., 0.], [0.8332857377177334, 0.37410113682803364], [1.3065632347567822, -0.2725543780020126], [2., 0.]],
                [[0., 0.], [0.6424535387861556, 0.2884275925294998], near, [2., 0.]],
            ],
        );
        let area = if circle {
            run(&mut s, "sketch.circle.center", json!({"center":[1,1],"radius":5}));
            25. * std::f64::consts::PI
        } else {
            run(&mut s, "sketch.line", json!({"points":[[-4,-4],[6,-4],[6,6],[-4,6]],"closed":true}));
            100.
        };
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", cut_at([1., 3.]));
        let saved = extrude_kind(&s);
        move_control(&mut s, near, [1.2334591664041141, -0.3012750600211272]);
        // Integral of y dx around the two cubics. The small end contributes less than 1e-12.
        let mut opened = crate::session_new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
        for plate in [&s, &opened] {
            check_spline_plate(plate, 2., area - 0.067_922_009_665, &[[1., 3.]]);
            assert_eq!(extrude_kind(plate), saved);
            assert_eq!(block_warning(plate), None);
            let ss = &plate.model.state().sketches[0];
            let (found, rebuilt) = solidcraft_doc::profile_selection_for_edit(ss, &saved).unwrap();
            assert!(rebuilt);
            assert_eq!(ss.profiles[found[0]].region.holes.len(), 2);
        }
        run(&mut opened, "sketch.edit", json!({"sketch":"S"}));
        run(&mut opened, "sketch.delete", json!({"entities":["s2"]}));
        run(&mut opened, "sketch.finish", json!({}));
        assert!(last_error(&opened).is_some());
    }
}

#[test]
fn moving_a_control_keeps_the_cut_above_three_crossing_splines() {
    let near = [59.172181387258725, -15.838761588490275];
    let mut s = plate_with_splines(
        300.,
        &[
            [[0., 0.], near, [131.7854746438927, 68.28434484172959], [200., 0.]],
            [[0., 0.], [37.88418772641946, -10.140552592532456], [131.81455101760446, 68.20987558996082], [200., 0.]],
            [[0., 0.], [78.71624768252615, -15.838761588490275], [131.84460406387396, 68.1831585878017], [200., 0.]],
        ],
    );
    run(&mut s, "sketch.line", json!({"points":[[200,0],[134.42240201457972,131.14771215286072],[0,0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", cut_at([120., 80.]));
    move_control(&mut s, near, [59.17107597707914, -15.844610175080488]);
    // Integrate up to the two lines from s3, s2, s3, s1 in turn. They exchange
    // places at x = 4.1307995992, 149.7069500916 and 199.5517246275.
    check_cut_and_reopen(&s, 3_600_000., 9_895.503_612_55);
    check_plate_side(&s, [195., 5.], [195., 4.74]);
}

#[test]
fn a_spline_pick_cannot_change_sides_when_the_tangents_separate() {
    let mut s = saved_spline_plate("twins");
    run(&mut s, "timeline.redefine", json!({"feature":3,"command":"solid.extrude","params":cut_at(RIGHT_SPLINE_PICK)}));
    let sk = s.doc_mut().sketch_mut(2).unwrap();
    let control = sk.points.iter_mut().find(|p| (p.pos.x - 6.783139823763132).abs() < 1e-8).unwrap();
    control.pos.y -= 0.0001;
    check_saved_cut_stops_on_plate(&mut s);
}

#[test]
fn a_mixed_spline_pick_keeps_both_sides_when_the_number_of_spans_changes() {
    let mut s = saved_spline_plate("twins");
    let mut params = cut_at(LEFT_SPLINE_PICK);
    params["profiles"] = json!([{"point":LEFT_SPLINE_PICK},{"curves":["s1","s3","s2"]}]);
    run(&mut s, "timeline.redefine", json!({"feature":3,"command":"solid.extrude","params":params}));
    let area = 0.511_141_162_613 + 0.000_030_358_473;
    check_spline_plate(&s, 2., area, &[LEFT_SPLINE_PICK, RIGHT_SPLINE_PICK]);
    let saved = s.doc.to_json();
    let design: Value = serde_json::from_str(&saved).unwrap();
    let picks = &design["features"][2]["profiles"]["picks"];
    assert_eq!(picks[1]["sides"][0][0]["spline"], true);
    let reopened = crate::session_new(solidcraft_doc::format::read(&saved).unwrap());
    check_spline_plate(&reopened, 2., area, &[LEFT_SPLINE_PICK, RIGHT_SPLINE_PICK]);
    for point in &mut s.doc_mut().sketch_mut(2).unwrap().points {
        point.pos = point.pos * 2.;
    }
    s.refresh();
    let scaled = [LEFT_SPLINE_PICK, RIGHT_SPLINE_PICK].map(|p| p.map(|x| x * 2.));
    check_spline_plate(&s, 2., 4. * area, &scaled);
}

#[test]
fn a_spline_pick_uses_the_outer_sides_even_with_a_split_hole() {
    let mut s = saved_spline_plate("twins");
    run(&mut s, "timeline.redefine", json!({"feature":3,"command":"solid.extrude","params":cut_at(LEFT_SPLINE_PICK)}));
    let [x, y] = LEFT_SPLINE_PICK;
    let sk = s.doc_mut().sketch_mut(2).unwrap();
    sk.add_circle([x, y].into(), 0.006, None, None).unwrap();
    sk.add_line([x - 0.009, y].into(), [x + 0.009, y].into(), None, None, None).unwrap();
    s.refresh();
    let ss = &s.model.state().sketches[0];
    let expected = solidcraft_sketch::profile_at_point(&ss.profiles, [1.8983863, 1.326125].into()).unwrap();
    let (indices, _) = solidcraft_doc::profile_selection_for_edit(ss, &extrude_kind(&s)).unwrap();
    assert_eq!(indices, [expected]);
}

#[test]
fn a_large_pick_cannot_lose_the_side_of_a_spline() {
    let mut s = saved_spline_plate("twins");
    let sk = s.doc_mut().sketch_mut(2).unwrap();
    for i in 0..solidcraft_doc::MAX_SIDED_PROFILES {
        sk.add_circle([30. + (i % 32) as f64, 10. + (i / 32) as f64].into(), 0.2, None, None).unwrap();
    }
    s.refresh();
    let ss = &s.model.state().sketches[0];
    let right = solidcraft_sketch::profile_at_point(&ss.profiles, RIGHT_SPLINE_PICK.into()).unwrap();
    let mut picked = vec![right];
    picked.extend(ss.profiles.iter().enumerate().filter(|(_, p)| p.outer_curves.len() == 1).map(|(i, _)| i));
    assert_eq!(picked.len(), solidcraft_doc::MAX_SIDED_PROFILES + 1);
    // Exceeding the side budget must not create an old-style pick of the left face.
    assert!(solidcraft_doc::capture_profile_selection(ss, &picked).is_err());
}

#[test]
fn a_saved_spline_pick_keeps_its_spans_when_the_corrected_boundary_passes_the_old_probe() {
    let mut s = plate_with_splines(
        300.,
        &[
            [[0., 0.], [44.28637985672634, 17.868748037982396], [118.34317558846466, -15.788040840877555], [200., 0.]],
            [[0., 0.], [51.61597975844621, 20.826108162850687], [118.3799395813712, -15.86550756284063], [200., 0.]],
            [[0., 0.], [56.42710039544362, 17.868748037982396], [118.53688427159813, -16.28315764447272], [200., 0.]],
        ],
    );
    run(&mut s, "sketch.line", json!({"points":[[200,0],[145.8733410940551,236.427617975261],[0,0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", cut_at([195.19632679498096, -0.8754086218667202]));
    let FeatureKind::Extrude { profiles, .. } = &mut s.doc_mut().features.last_mut().unwrap().kind else { panic!("extrude") };
    *profiles = ProfileSel::Curves { loops: vec![vec!["s1".into(), "s2".into()]], sides: vec![], holes: vec![] };
    s.refresh();
    // Integrate s1 minus s2 from their crossing at x = 189.78629860
    // to the common end at x = 200. The old probe lies above s1.
    check_cut_and_reopen(&s, 3_600_000., 0.019_247_578_533);
}

#[test]
fn a_saved_spline_cut_keeps_the_arc_and_six_spans_among_five_candidates() {
    // The integral of (x dy - y dx)/2 along s3 between t = 0.5727874914
    // and 0.7091936877 and the long arc of c1.
    let s = check_saved_spline_plate("circle-spans", 0.051_881_639_884, &[[1.25, 0.50]]);
    check_plate_side(&s, [1.25, 0.50], [1.25, 0.43]);
}

#[test]
fn a_saved_spline_cut_follows_the_corrected_crossings_of_three_splines() {
    // Integrate under s1 and above s2 then s3. The lower boundary
    // switches at x = 1.33076806219 and meets s1 at x = 2.09263115364.
    check_saved_spline_plate("three-sides", 0.015_773_624_220, &[[0.87149824, -0.29634855]]);
}

#[test]
fn a_saved_spline_cut_keeps_both_parts_of_a_whole_lens() {
    // Integral between s1 and s2, including the small end that s3 cuts
    // off between x = 0.01435062254 and x = 0.03344337049.
    let end = [0.016, -0.0000796];
    let mut s = check_saved_spline_plate("whole-lens", 9.795_038_052_412, &[[11.09943046, -0.31354346], end]);
    let mut ss = (*s.model.state().sketches[0]).clone();
    let small = solidcraft_sketch::profile_at_point(&ss.profiles, end.into()).unwrap();
    ss.profiles.remove(small);
    assert!(solidcraft_doc::profile_selection_indices_lenient(&ss, &extrude_kind(&s)).is_err());
    // A second divider also cuts the old graph. The three pieces must
    // still give the whole lens, with no extra hole.
    s.doc_mut().sketch_mut(2).unwrap().add_line([8., -1.].into(), [8., 0.4].into(), None, None, None).unwrap();
    s.refresh();
    check_spline_plate(&s, 2., 9.795_038_052_412, &[[11.09943046, -0.31354346], [6., -0.2], end]);
    s.doc_mut().sketch_mut(2).unwrap().add_circle([11.09943, -0.31354].into(), 0.05, None, None).unwrap();
    check_saved_cut_stops_on_plate(&mut s);
}

#[test]
fn a_saved_spline_cut_keeps_the_side_of_the_saved_body_when_a_chord_moves() {
    // The 0.69.0 body has its cut between s1 and s3, ending on two
    // chords near x = 0.622. The corrected outline meets s2 at
    // x = 0.6193227332 and 0.6277187677. A new pick below s1 is distinct.
    let upper = [0.194783584, 0.125];
    let lower = [0.194783584, 0.123760522];
    let mut s = check_saved_spline_plate("short-ends", 0.000_823_047_015, &[upper]);
    check_plate_side(&s, upper, lower);
    run(&mut s, "timeline.redefine", json!({"feature":3,"command":"solid.extrude","params":cut_at(lower)}));
    check_spline_plate(&s, 2., 0.000_638_495_095, &[lower]);
    check_plate_side(&s, lower, upper);
}

#[test]
fn a_whole_spline_pick_saved_by_0_69_0_rebuilds_at_the_crossing_near_the_corner() {
    let _installed = crate::session();
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/tests/fixtures/spline-corner-0.69.0.sc");
    let bytes = std::fs::read(path).unwrap();
    let (mut s, _) = Session::opened_container_at(&bytes, path, solidcraft_kernel::Validation::default(), false).unwrap();
    let ProfileSel::WholeBoundaries { profiles } = extrude_kind(&s) else { panic!("expected the original whole-source pick") };
    assert_eq!(profiles[0].outer, ["l1", "l2", "s1"]);
    assert!(profiles[0].holes.is_empty());
    // The line meets s1 again at t = 0.0295415658. The area above that
    // arc is the triangle minus the integral between the line and s1.
    check_cut_and_reopen(&s, 3_600_000., 1.745_734_230_330);
    let id = s.model.state().sketches[0].feature;
    let feature = s.doc.features.last().unwrap().id;
    let saved = ProfileSel::WholeBoundaries { profiles };
    let params = json!({"sketch": id, "direction": "negative", "distance": 3, "operation": "auto", "profiles": saved.clone()});
    // A new command cannot create this reference. A depth edit retains it
    // and auto still cuts into the plate rather than adding a second body.
    assert!(s.execute("solid.extrude", &params).is_err());
    run(&mut s, "timeline.redefine", json!({"feature": feature, "command": "solid.extrude", "params": params}));
    assert_eq!(extrude_kind(&s), saved);
    let volumes = exact_volumes(&s);
    assert_eq!(volumes.len(), 1);
    assert!((3_600_000. - volumes[0] - 3. * 1.745_734_230_330).abs() < 1e-5);
    s.doc_mut().sketch_mut(id).unwrap().add_circle(cad_values::Vec2::new(1., 0.7), 0.05, None, None).unwrap();
    s.refresh();
    assert!(last_error(&s).is_some_and(|e| e.contains("complete source profile")));
    assert!((exact_volumes(&s)[0] - 3_600_000.).abs() < 1e-6);
}

#[test]
fn a_trimmed_corner_and_a_spline_crossing_recover_in_the_same_selection() {
    use cad_values::Vec2;
    use solidcraft_doc::{WholeProfileBoundary, profile_selection_for_edit, profile_selection_indices, profile_selection_indices_lenient};

    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    for points in [[[0., 0.], [0.24, 0.48], [0.9, 0.02], [2., 0.]], [[2., 0.], [0.9, 0.018], [0.18, 0.36], [0., 0.]]] {
        run(&mut s, "sketch.spline.control_point", json!({"points":points}));
    }
    // The closing line crosses s1 before its first sample. A separate rectangle lost a corner.
    run(&mut s, "sketch.line", json!({"points":[[2,0],[1,1.8],[0,0]]}));
    run(&mut s, "sketch.line", json!({"points":[[5,0],[7,0],[8,1],[8,3],[5,3]],"closed":true,"ids":["a","trim","b","c","d"]}));
    run(&mut s, "sketch.finish", json!({}));
    let ss = &s.model.state().sketches[0];
    let at = |x, y| solidcraft_sketch::profile_at_point(&ss.profiles, Vec2::new(x, y)).unwrap();
    let spline = WholeProfileBoundary { outer: vec!["l1".into(), "l2".into(), "s1".into()], holes: vec![] };
    let rectangle = WholeProfileBoundary { outer: vec!["a".into(), "b".into(), "c".into(), "d".into()], holes: vec![] };
    let trimmed = ProfileSel::WholeBoundaries { profiles: vec![rectangle.clone()] };
    assert_eq!(profile_selection_for_edit(ss, &trimmed).unwrap(), (vec![at(6., 1.)], false));
    let mut profiles = vec![spline, rectangle];
    let mut expected = vec![at(1., 0.7), at(6., 1.)];
    for _ in 0..2 {
        let saved = ProfileSel::WholeBoundaries { profiles: profiles.clone() };
        assert!(profile_selection_indices(ss, &saved).is_err());
        let (found, notes) = profile_selection_indices_lenient(ss, &saved).unwrap();
        assert_eq!(found, expected);
        assert_eq!(notes.len(), 2);
        assert_eq!(profile_selection_for_edit(ss, &saved).unwrap(), (found, true));
        profiles.reverse();
        expected.reverse();
    }
}

#[test]
fn a_default_cut_takes_all_five_regions_between_three_splines() {
    let mut s = plate_with_splines(
        300.,
        &[
            [[0., 0.], [7.683674446354387, 6.145670644887353], [15.329648908531311, -0.3664970638591232], [20., 0.]],
            [[0., 0.], [7.476961456381819, 5.980334390304878], [15.349121947685777, -0.41042615553087153], [20., 0.]],
            [[0., 0.], [6.037840337017549, 6.145670644887353], [15.340619904042525, -0.3876179587687896], [20., 0.]],
        ],
    );
    run(&mut s, "sketch.finish", json!({}));
    cut_material(&mut s);
    assert_eq!(s.model.state().sketches[0].profiles.len(), 5);
    // Integrate y dx along the top (3, 1) and bottom (2, 3, 2) boundaries.
    // They change curves at x = 6.9013488785 and x = 8.7600788735, 17.8095978995 respectively.
    check_cut_and_reopen(&s, 3_600_000., 2.376_154_704_658);
}

#[test]
fn a_point_above_three_splines_follows_the_upper_boundary() {
    let mut s = plate_with_splines(
        300.,
        &[
            [[0., 0.], [8.268689638224533, -0.1385332121687095], [9.984939970636184, 5.13520074181543], [20., 0.]],
            [[0., 0.], [10.166481045963886, -0.17032871438769973], [10.012276427752612, 5.150846731018764], [20., 0.]],
            [[0., 0.], [11.136992390416284, -0.1385332121687095], [9.999779616882623, 5.182922225975418], [20., 0.]],
        ],
    );
    run(&mut s, "sketch.line", json!({"points": [[20, 0], [5.7386671218919165, 27.57110032914099], [0, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", cut_at([6.870740991348077, 6.354521566009585]));
    let profiles = &s.model.state().sketches[0].profiles;
    assert_eq!(profiles.len(), 8);
    // Between x = 0 and the first crossing the integral of the gap between splines 3 and 1 is 0.000099231317.
    assert!(profiles.iter().any(|p| (p.area - 0.000_099_231_317).abs() < 1e-10));
    // The upper boundary switches from spline 3 to 1 at x = 0.3711968268 and back at 12.3411127971.
    // Subtract its integral of y dx from the area of the triangle.
    check_cut_and_reopen(&s, 3_600_000., 10. * 27.57110032914099 - 24.182_713_060_158);
}

#[test]
fn a_cut_around_two_splines_keeps_all_three_lenses() {
    use solidcraft_geom::Seg2Geom;

    let mut s = plate_with_splines(
        3000.,
        &[
            [[0., 0.], [76.1562353387839, -6.865830649153235], [106.18492498073562, 52.75180294741338], [200., 0.]],
            [[200., 0.], [106.02624126554448, 52.86216662531951], [62.672368850880076, -5.65019881822168], [0., 0.]],
        ],
    );
    run(&mut s, "sketch.line", json!({"points": [[-400, -400], [600, -400], [600, 600], [-400, 600]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    let pick = [83.60683234749882, 11.772918088186435];
    run(&mut s, "solid.extrude", cut_at(pick));
    let profiles = &s.model.state().sketches[0].profiles;
    let square = profiles.iter().find(|p| p.contains(cad_values::Vec2::new(pick[0], pick[1]))).unwrap();
    assert_eq!(square.region.holes.len(), 3);
    for hole in &square.region.holes {
        assert_eq!(hole.segs.len(), 2);
        assert_eq!(hole.segs[0].end(), hole.segs[1].start());
        assert_eq!(hole.segs[1].end(), hole.segs[0].start());
    }
    assert!(profiles.iter().any(|p| (p.area - 0.000_035_984_066).abs() < 1e-10));
    // The cubics cross at x = 138.771198304 and 199.017187487. Integrate the difference
    // of their heights on each of the three intervals, reversing the sign in the middle.
    let holes = 172.955_113_409_48 + 4.710_391_173_03 + 0.000_035_984_066;
    check_cut_and_reopen(&s, 360_000_000., 1_000_000. - holes);
}

fn extruded_lens(h: f64, g: f64) -> Session {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    for y in [h, g] {
        run(&mut s, "sketch.spline.control_point", json!({"points": [[0, 0], [1, y], [2, 0], [3, 0]]}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "profiles": [{"curves": ["s1", "s2"]}], "distance": 2}));
    s
}

#[test]
fn a_line_across_a_saved_spline_lens_keeps_both_parts_of_the_extrusion() {
    for (h, g, line) in [
        // The horizontal line cuts the upper spline above all its sampled chords.
        (0.0025_f64, -0.0025, [[-1., 0.001], [4., 0.001]]),
        // The chords of the two halves miss the interior of this thin lens.
        (0.0025, 0.00255, [[1.5, -1.], [1.5, 1.]]),
    ] {
        let mut s = extruded_lens(h, g);
        let saved = extrude_kind(&s);
        // The integral of y = h x (3 - x)² / 9 from 0 to 3 is 3h/4.
        let volume = 2. * 0.75 * (h - g).abs();
        assert!((exact_volumes(&s)[0] - volume).abs() < 1e-10);
        run(&mut s, "sketch.edit", json!({"sketch": "S"}));
        run(&mut s, "sketch.line", json!({"points": line}));
        run(&mut s, "sketch.finish", json!({}));
        let ss = &s.model.state().sketches[0];
        assert!(solidcraft_doc::profile_selection_indices(ss, &saved).is_err());
        let (pieces, notes) = solidcraft_doc::profile_selection_indices_lenient(ss, &saved).unwrap();
        assert_eq!(pieces.len(), 2);
        assert!(notes.iter().any(|note| note.contains("cut by another curve now")));
        assert_eq!(last_error(&s), None);
        assert!((exact_volumes(&s).iter().sum::<f64>() - volume).abs() < 1e-10);
    }
}

#[test]
fn an_unresolved_interior_spline_touch_never_cuts_both_lobes_or_the_square() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"corner":[-5,-5,-10]}));
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"S"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[-4,-4],"p1":[4,4]}));
    for control in [[2., -0.6875], [3., -1.26953125]] {
        run(&mut s, "sketch.spline.control_point", json!({"points":[[0,0],[1,1.5625],control,[3,0]]}));
    }
    run(&mut s, "sketch.finish", json!({}));
    // The lobes touch at (1.875, 0.10986328125). Neither point can
    // name their union or the square outside them.
    for point in [[0.890625, 0.52], [2.671875, -0.2]] {
        let error = s.execute("solid.extrude", &cut_at(point)).unwrap_err();
        assert!(error.to_string().contains("unknown profile"), "{error}");
        assert!((exact_volumes(&s)[0] - 1000.).abs() < 1e-10);
    }
}

#[test]
fn a_projected_line_above_the_chords_never_adds_the_square_to_a_spline_pick() {
    // At x = 1 the upper curve reaches 0.0025 * 4/9, but its chords reach only 0.0025 * 3/8.
    // The projected lines cross opposite splines. Either end must select the whole lens.
    for (pick, exact) in [([1., 0.00105], false), ([1., -0.00105], false), ([1., 0.], false), ([1., 0.00105], true)] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"corner":[-5,-5,-10]}));
        run(&mut s, "sketch.create", json!({"plane":"XY","name":"R"}));
        for y in [0.001, -0.001] {
            run(&mut s, "sketch.line", json!({"points":[[-1,y],[3.5,y]]}));
        }
        run(&mut s, "sketch.finish", json!({}));
        start_curved_lens(&mut s, [0.0025, -0.0025]);
        let refs = ["l1", "l2"].map(|curve| json!({"sketch":"R","curve":curve}));
        run(&mut s, "sketch.project", json!({"refs":refs,"construction":false}));
        run(&mut s, "sketch.finish", json!({}));
        let mut cut = cut_at(pick);
        cut["exact_regions"] = json!(exact);
        run(&mut s, "solid.extrude", cut);
        // Integrate 0.0025 x (3 - x)^2 / 9 - 0.001 between the crossings for the top piece.
        let area = if exact { 0.000_054_406_213_825 } else { 0.00375 };
        check_cut_and_reopen(&s, 1000., area);
    }
}

#[test]
fn a_projected_spline_keeps_the_drawn_half_of_the_lens_before_and_after_a_cut() {
    // A projected lower half is outside the drawn loop. A narrow pair of
    // splines can leave either the upper tip or the lower half unresolved.
    for (pick_y, gap) in [(Some(0.00105), None), (Some(0.0002), None), (None, None), (None, Some(-0.0005)), (None, Some(0.001025))] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length":100,"width":100,"height":10,"corner":[-50,-50,-10]}));
        run(&mut s, "sketch.create", json!({"plane":"XY","name":"R"}));
        run(&mut s, "sketch.line", json!({"points":[[-1,0.001],[3.5,0.001]]}));
        run(&mut s, "sketch.spline.control_point", json!({"points":[[0,0],[1,-0.0025],[2,0],[3,0]]}));
        let mut curves = vec!["l1", "s1"];
        if pick_y.is_some() {
            // The piece next to the chord has only straight sides. Picking it
            // or the tip above the other divider must select the same area.
            run(&mut s, "sketch.line", json!({"points":[[0.75,0],[1,0.0005],[1.25,0]],"ids":["a","b"]}));
            curves.extend(["a", "b"]);
        }
        if let Some(y) = gap {
            for points in narrow_spline_pair(y) {
                run(&mut s, "sketch.spline.control_point", json!({"points":points}));
            }
            curves.extend(["s2", "s3"]);
        }
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sketch.create", json!({"plane":"XY","name":"S"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0":[-4,-4],"p1":[4,4]}));
        run(&mut s, "sketch.spline.control_point", json!({"points":[[0,0],[1,0.0025],[2,0],[3,0]]}));
        run(&mut s, "sketch.line", json!({"points":[[0,0],[3,0]]}));
        let mut cut = cut_at([1., 0.00105]);
        if pick_y.is_none() {
            run(&mut s, "sketch.finish", json!({}));
            cut["profiles"] = json!([{"curves":["s1","l5"]}]);
            run(&mut s, "solid.extrude", cut.clone());
            run(&mut s, "sketch.edit", json!({"sketch":"S"}));
        }
        let refs = curves.into_iter().map(|curve| json!({"sketch":"R","curve":curve})).collect::<Vec<_>>();
        run(&mut s, "sketch.project", json!({"refs":refs,"construction":false}));
        run(&mut s, "sketch.finish", json!({}));
        let ss = &s.model.state().sketches[1];
        let material = solidcraft_doc::profile_selection_indices(ss, &ProfileSel::DrawnMaterial).unwrap();
        let area = material.iter().map(|&i| ss.profiles[i].area).sum::<f64>();
        assert!((area - (64. - 0.001875)).abs() < 1e-10, "{area}");
        assert_eq!(ss.profiles.iter().any(|p| p.unresolved_boundary), gap.is_some());
        if gap.is_some_and(|y| y > 0.) {
            check_saved_cut_stops(&mut s, "no profile of S is bounded by exactly");
            continue;
        }
        if let Some(y) = pick_y {
            let index = solidcraft_sketch::profile_at_point(&ss.profiles, cad_values::Vec2::new(1., y)).unwrap();
            assert!(!material.contains(&index));
            cut["profiles"] = json!([index]);
            run(&mut s, "solid.extrude", cut);
        }
        check_cut_and_reopen(&s, 100_000., 0.001875);
    }
}

#[test]
fn a_projection_only_joins_the_parts_of_the_lens_it_cuts() {
    // The thin strip between the upper spline and the arc shares a curve
    // with the lens. Neither the line across the rectangle nor the lower cut divides it.
    // The cubics enclose 0.006 mm². The strip volume is R² (a - sin a) - 0.012,
    // with a = 4 atan(0.00305 / 1.5) and R = (1.5² + 0.00305²) / (2 * 0.00305).
    let arc = json!({"start":[0,0],"through":[1.5,0.00305],"end":[3,0]});
    for (line, duplicate_arc, point, volume) in [
        ([[60., 2.], [60., 8.]], false, [1.5, 0.003025], 0.000_200_010_088_038),
        ([[60., 2.], [60., 8.]], true, [1.5, 0.003025], 0.000_200_010_088_038),
        ([[60., 2.], [60., 8.]], false, [1.5, 0.0015], 0.012),
        ([[-1., -0.0005], [4., -0.0005]], false, [1.5, 0.0015], 0.012),
    ] {
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({"plane":"XY","name":"R"}));
        run(&mut s, "sketch.line", json!({"points":line}));
        let mut refs = vec![json!({"sketch":"R","curve":"l1"})];
        if duplicate_arc {
            // The first arc supplies the edge id even after the second is drawn.
            run(&mut s, "sketch.arc.three_point", arc.clone());
            refs.push(json!({"sketch":"R","curve":"a1"}));
        }
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sketch.create", json!({"plane":"XY","name":"S"}));
        run(&mut s, "sketch.project", json!({"refs":refs,"construction":false}));
        for y in [0.004, -0.004] {
            run(&mut s, "sketch.spline.control_point", json!({"points":[[0,0],[1,0.004],[2,y],[3,0]]}));
        }
        run(&mut s, "sketch.arc.three_point", arc.clone());
        run(&mut s, "sketch.rectangle.two_point", json!({"p0":[58,3],"p1":[62,7]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch":"S","distance":2,"profiles":[{"point":point}]}));
        assert!((exact_volumes(&s).iter().sum::<f64>() - volume).abs() < 1e-10);
    }
}

#[test]
fn a_projected_arc_on_the_disc_does_not_add_the_ring_around_it() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"R"}));
    let arc = |r: f64| json!({"start":[0,r],"through":[r,0],"end":[0,-r]});
    run(&mut s, "sketch.arc.three_point", arc(0.149));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"S"}));
    run(&mut s, "sketch.project", json!({"refs":[{"sketch":"R","curve":"a1"}],"construction":false}));
    for r in [0.149, -0.149, 0.15, -0.15] {
        run(&mut s, "sketch.arc.three_point", arc(r));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch":"S","distance":2,"profiles":[{"point":[0,0]}]}));
    assert!((exact_volumes(&s).iter().sum::<f64>() - 2. * std::f64::consts::PI * 0.149 * 0.149).abs() < 1e-10);
}

#[test]
fn a_projection_can_split_a_lens_and_hide_a_separate_loop_without_changing_the_count() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"R"}));
    run(&mut s, "sketch.line", json!({"points":[[-1,0.001],[3.5,0.001]]}));
    run(&mut s, "sketch.spline.control_point", json!({"points":[[10,0],[10. + CLOSE_CONTROL,5],[24,0],[30,0]]}));
    run(&mut s, "sketch.finish", json!({}));
    start_curved_lens(&mut s, [0.0025, -0.0025]);
    run(&mut s, "sketch.spline.control_point", json!({"points":[[10,0],[17,5],[24,0],[30,0]]}));
    run(&mut s, "sketch.line", json!({"points":[[30,0],[20,30],[10,0]]}));
    let refs = ["l1", "s1"].map(|curve| json!({"sketch":"R","curve":curve}));
    run(&mut s, "sketch.project", json!({"refs":refs,"construction":false}));
    run(&mut s, "sketch.finish", json!({}));
    let ss = &s.model.state().sketches[1];
    assert_eq!(ss.profiles.len(), solidcraft_sketch::find_drawn_profiles(&ss.sketch).len());
    run(&mut s, "solid.extrude", json!({"sketch":"S","distance":2,"profiles":[{"point":[1,0.00105]}]}));
    assert!((exact_volumes(&s).iter().sum::<f64>() - 0.0075).abs() < 1e-10);
}

fn narrow_spline_pair(y: f64) -> [[[f64; 2]; 4]; 2] {
    [0.7497, 0.7497001].map(|x| [[0.749, y], [x, y + 0.000001], [0.7504, y], [0.751, y]])
}

#[test]
fn a_projected_divider_keeps_the_whole_lens_or_refuses_an_unresolved_piece() {
    for (y, inside) in [(0.001065234375, true), (0.75, false)] {
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({"plane":"XY","name":"R"}));
        run(&mut s, "sketch.line", json!({"points":[[1.5,-1],[1.5,1]]}));
        for points in narrow_spline_pair(y) {
            run(&mut s, "sketch.spline.control_point", json!({"points":points}));
        }
        run(&mut s, "sketch.finish", json!({}));
        start_curved_lens(&mut s, [0.0025, 0.00255]);
        let refs = ["l1", "s1", "s2"].map(|curve| json!({"sketch":"R","curve":curve}));
        run(&mut s, "sketch.project", json!({"refs":refs,"construction":false}));
        run(&mut s, "sketch.finish", json!({}));
        let mut params = json!({"sketch":"S","distance":2,"profiles":[{"point":[2.25,0.000355078125]}]});
        if inside {
            let err = s.execute("solid.extrude", &params).unwrap_err();
            assert!(err.to_string().contains("no profile of S is bounded by exactly"), "{err}");
            assert!(s.model.state().bodies.is_empty());
            params["exact_regions"] = json!(true);
        }
        run(&mut s, "solid.extrude", params);
        let volume = if inside { 0.0000234375 } else { 0.000075 };
        assert!((exact_volumes(&s).iter().sum::<f64>() - volume).abs() < 1e-10);
    }
}

#[test]
fn a_split_lens_needs_both_halves_but_no_point_in_a_separate_lens() {
    let separate =
        [[[0., 0.1], [0.03225, 0.103225], [0.06225, 0.102776], [0.09, 0.1]], [[0., 0.1], [0.0285, 0.10285], [0.0585, 0.10315], [0.09, 0.1]]];
    // Two nearly coincident curves leave the left half with an unresolved hole.
    let hole = narrow_spline_pair(0.001065234375);
    for (curves, inside) in [(separate, false), (hole, true)] {
        let mut s = extruded_lens(0.0025, 0.00255);
        run(&mut s, "sketch.edit", json!({"sketch": "S"}));
        run(&mut s, "sketch.line", json!({"points": [[1.5, -1.], [1.5, 1.]]}));
        for points in curves {
            run(&mut s, "sketch.spline.control_point", json!({"points": points}));
        }
        run(&mut s, "sketch.finish", json!({}));
        if inside {
            assert!(s.model.state().sketches[0].profiles.iter().any(|p| p.unresolved_boundary));
            assert!(last_error(&s).is_some_and(|e| e.contains("no profile of S is bounded by exactly")));
        } else {
            assert_eq!(last_error(&s), None);
            assert!((exact_volumes(&s).iter().sum::<f64>() - 0.000075).abs() < 1e-10);
        }
    }
}

/// The 0.69.0 release CLI saved the pick at (10, 15) in #31524 as the four sides of the square.
#[test]
fn a_crossing_spline_cut_saved_by_0_69_0_keeps_the_saved_body_until_undo() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/crossing-splines-0.69.0.sc");
    let mut s = crate::session();
    s.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = exact_volumes(&s)[0];
    assert!((saved - 87_201.974_639_660_4).abs() < 1e-5, "{saved}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Body1 came out differently") && said.contains("Undo"), "{said}");
    assert!((exact_volumes(&s)[0] - saved).abs() < 1e-6);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(last_error(&s), None);
    // The rebuilt square excludes the triangle down to the lower of the two splines.
    let hole = 300. - 25.5 + 0.493_570_545_558_63;
    let rebuilt = exact_volumes(&s)[0];
    assert!((rebuilt - (100_000. - 2. * (6400. - hole))).abs() < 1e-5, "{rebuilt}");
}

fn check_saved_cut_stops(s: &mut Session, reason: &str) {
    s.refresh();
    let mut reopened = crate::session_new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
    for session in [s, &mut reopened] {
        let err = last_error(session).expect("a missing hole must not enlarge the cut");
        assert!(err.contains(reason), "{err}");
        let measured = run(session, "inspect.measure", json!({}));
        assert!((measured["total"]["volume_mm3"].as_f64().unwrap() - 100_000.).abs() < 1e-6);
    }
}

#[test]
fn a_saved_cut_does_not_fill_a_missing_spline_hole() {
    for (sided, split) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut s = plate_with_crossing_splines(false, !sided, 8.);
        if sided {
            run(&mut s, "sketch.circle.center", json!({"center":[0,-5],"radius":40}));
            run(&mut s, "sketch.line", json!({"points":[[-40,-5],[40,-5]]}));
        }
        run(&mut s, "sketch.finish", json!({}));
        let ss = &s.model.state().sketches[0];
        let id = ss.feature;
        let mut cut = cut_at([-20., 15.]);
        if sided {
            // Both halves have the same curve IDs. The index saves the sides of the upper half.
            let upper = solidcraft_sketch::profile_at_point(&ss.profiles, cad_values::Vec2::new(-20., 15.)).unwrap();
            cut["profiles"] = json!([upper]);
        }
        run(&mut s, "solid.extrude", cut);
        assert_eq!(last_error(&s), None);
        assert_eq!(matches!(extrude_kind(&s), ProfileSel::SidedCurves { .. }), sided);
        let sk = s.doc_mut().sketch_mut(id).unwrap();
        bring_splines_together(sk);
        if split {
            sk.add_line(cad_values::Vec2::new(-30., -40.), cad_values::Vec2::new(-30., 40.), None, None, None).unwrap();
        }
        check_saved_cut_stops(&mut s, "no profile of S is bounded by exactly");
    }
}

#[test]
fn saved_material_keeps_a_spline_hole_whether_or_not_another_hole_remains() {
    for another_hole in [false, true] {
        let mut s = plate_with_crossing_splines(false, true, 8.);
        if another_hole {
            run(&mut s, "sketch.circle.center", json!({"center":[-20,-15],"radius":2}));
        }
        run(&mut s, "sketch.finish", json!({}));
        let id = s.model.state().sketches[0].feature;
        run(&mut s, "solid.extrude", json!({"sketch":"S","distance":2,"direction":"negative","operation":"cut"}));
        assert_eq!(last_error(&s), None);
        assert_eq!(extrude_kind(&s), ProfileSel::DrawnMaterialFilled);
        bring_splines_together(s.doc_mut().sketch_mut(id).unwrap());
        check_saved_cut_stops(&mut s, "unresolved spline boundary in S");
    }
}

#[test]
fn an_index_cannot_select_a_profile_with_a_missing_spline_hole() {
    let mut s = plate_with_crossing_splines(false, true, CLOSE_CONTROL);
    run(&mut s, "sketch.circle.center", json!({"center":[45,15],"radius":1}));
    run(&mut s, "sketch.finish", json!({}));
    let ss = &s.model.state().sketches[0];
    let square = ss.profiles.iter().position(|p| p.area > 6000.).unwrap();
    let disc = solidcraft_sketch::profile_at_point(&ss.profiles, cad_values::Vec2::new(45., 15.)).unwrap();
    let pick = |i| ProfileSel::Indices { indices: vec![i] };
    assert_eq!(solidcraft_doc::select_profiles(ss, &pick(disc)).unwrap().len(), 1);
    for sel in [pick(square), ProfileSel::Mixed { picks: vec![pick(disc), pick(square)] }] {
        assert!(solidcraft_doc::profile_selection_indices(ss, &sel).is_err());
        assert!(solidcraft_doc::select_profiles(ss, &sel).is_err());
    }
}

#[test]
fn a_whole_sketch_cut_cannot_drop_an_unresolved_spline_island() {
    let mut s = plate_with_crossing_splines(false, false, CLOSE_CONTROL);
    run(&mut s, "sketch.circle.center", json!({"center":[30,15],"radius":1}));
    run(&mut s, "sketch.finish", json!({}));
    let ss = &s.model.state().sketches[0];
    assert_eq!(ss.profiles.len(), 1);
    assert!(!ss.profiles[0].unresolved_boundary);
    for sel in [ProfileSel::All, ProfileSel::DrawnMaterial] {
        assert!(solidcraft_doc::profile_selection_indices(ss, &sel).is_err());
        assert!(solidcraft_doc::select_profiles(ss, &sel).is_err());
    }
    let mut cut = json!({"sketch":"S","distance":2,"direction":"negative","operation":"cut"});
    for explicit in [false, true] {
        if explicit {
            cut["profiles"] = json!("all");
        }
        let err = s.execute("solid.extrude", &cut).unwrap_err();
        assert!(err.to_string().contains("unresolved spline boundary in S"), "{err}");
    }
    run(&mut s, "solid.extrude", cut_at([30., 15.]));
    let measured = run(&mut s, "inspect.measure", json!({}));
    assert!((measured["total"]["volume_mm3"].as_f64().unwrap() - (100_000. - std::f64::consts::TAU)).abs() < 1e-6);
}

#[test]
fn an_unresolved_pair_outside_a_shared_corner_keeps_the_rectangle_selectable() {
    // The rotation (cos = 0.8, sin = 0.6) makes the boxes share a
    // segment, although the curves still meet only at the corner.
    for (rotated, corners, pick, area) in [
        (false, [[-10., -10.], [0., -10.], [0., 0.], [-10., 0.]], [-5., -5.], 100.),
        (true, [[-2., 986.], [6., 992.], [0., 1000.], [-8., 994.]], [-1., 993.], 100.),
        // The boxes overlap. Both splines pass above the inclined side.
        (false, [[0., 0.], [3., 1.], [4., -2.], [1., -3.]], [2., -1.], 10.),
        (false, [[0., 0.], [6., 2.], [8., -4.], [2., -6.]], [4., -2.], 40.),
    ] {
        let mut s = plate_with_crossing_splines(rotated, false, CLOSE_CONTROL);
        run(&mut s, "sketch.line", json!({"points":corners,"closed":true}));
        run(&mut s, "sketch.finish", json!({}));
        let ss = &s.model.state().sketches[0];
        let index = solidcraft_sketch::profile_at_point(&ss.profiles, cad_values::Vec2::new(pick[0], pick[1])).unwrap();
        let selected = solidcraft_doc::select_profiles(ss, &ProfileSel::Indices { indices: vec![index] }).unwrap();
        assert_eq!(selected.len(), 1);
        assert!((selected[0].area() - area).abs() < 1e-8);
        for sel in [ProfileSel::All, ProfileSel::DrawnMaterial] {
            assert!(solidcraft_doc::select_profiles(ss, &sel).is_err());
        }
        run(&mut s, "solid.extrude", cut_at(pick));
        let measured = run(&mut s, "inspect.measure", json!({}));
        assert!((measured["total"]["volume_mm3"].as_f64().unwrap() - (100_000. - 2. * area)).abs() < 1e-6);
    }

    // Both ends are on the bottom edge, but the splines enter the rectangle.
    let mut s = plate_with_crossing_splines(false, false, CLOSE_CONTROL);
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[-20,0],"p1":[40,40]}));
    run(&mut s, "sketch.finish", json!({}));
    for x in [-10., 10.] {
        let err = s.execute("solid.extrude", &cut_at([x, 15.])).unwrap_err();
        assert!(err.to_string().contains("unknown profile"), "{err}");
    }
}

#[test]
fn a_whole_sketch_pick_checks_projected_splines_only_when_it_uses_the_projections() {
    for (drawn, enclosing) in [(false, false), (true, false), (true, true)] {
        let mut s = plate_with_crossing_splines(false, false, CLOSE_CONTROL);
        run(&mut s, "sketch.circle.center", json!({"center":[30,15],"radius":1}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sketch.create", json!({"plane":"XY","name":"P"}));
        let refs = ["c1", "s1", "s2", "right", "left"].map(|curve| json!({"sketch":"S","curve":curve}));
        run(&mut s, "sketch.project", json!({"refs":refs,"construction":false}));
        if enclosing {
            run(&mut s, "sketch.rectangle.two_point", json!({"p0":[-40,-40],"p1":[40,40]}));
        } else if drawn {
            run(&mut s, "sketch.circle.center", json!({"center":[-30,15],"radius":2}));
        }
        run(&mut s, "sketch.finish", json!({}));
        let ss = &s.model.state().sketches[1];
        for sel in [ProfileSel::All, ProfileSel::DrawnMaterial] {
            assert_eq!(solidcraft_doc::profile_selection_indices(ss, &sel).is_ok(), drawn);
            let result = solidcraft_doc::select_profiles(ss, &sel);
            if enclosing {
                let profiles = result.unwrap();
                assert_eq!(profiles.len(), 1);
                assert!((profiles[0].area() - 6400.).abs() < 1e-8);
            } else if drawn {
                let profiles = result.unwrap();
                assert_eq!(profiles.len(), 1);
                let disc = ss.profiles.iter().find(|p| p.contains(cad_values::Vec2::new(-30., 15.))).unwrap();
                assert_eq!(profiles[0], disc.region);
            } else {
                assert!(result.unwrap_err().to_string().contains("unresolved spline boundary in P"));
            }
        }
        if enclosing {
            let square = ss.profiles.iter().position(|p| p.area > 6000.).unwrap();
            let direct = ProfileSel::Indices { indices: vec![square] };
            assert!(solidcraft_doc::select_profiles(ss, &direct).is_err());
            let cut = json!({"sketch":"P","profiles":{"type":"drawn_material"},"distance":2,"direction":"negative","operation":"cut"});
            run(&mut s, "solid.extrude", cut);
            let measured = run(&mut s, "inspect.measure", json!({}));
            assert!((measured["total"]["volume_mm3"].as_f64().unwrap() - 87_200.).abs() < 1e-6);
        }
    }
}

#[test]
fn drawn_material_keeps_a_disc_inside_a_thin_spline_hole() {
    // At x = 1 the upper cubic reaches 0.0025 * 4/9. Its sampled
    // outline peaks at x = 1.5 at only 0.0025 * 3/8, below both discs.
    for (y, inside, shifted) in [(0.00102, true, false), (0.0013, false, false), (0.00102, true, true)] {
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({"plane":"XY","name":"S"}));
        // The shifted square's centroid is inside the lens but above its chords.
        let square = if shifted { json!({"p0":[-3,-3.99905],"p1":[5,4.00095]}) } else { json!({"p0":[-4,-4],"p1":[4,4]}) };
        run(&mut s, "sketch.rectangle.two_point", square);
        for h in [0.0025, -0.0025] {
            run(&mut s, "sketch.spline.control_point", json!({"points":[[0,0],[1,h],[2,0],[3,0]]}));
        }
        run(&mut s, "sketch.circle.center", json!({"center":[1,y],"radius":0.00005}));
        run(&mut s, "sketch.finish", json!({}));
        let ss = &s.model.state().sketches[0];
        let disc = solidcraft_sketch::profile_at_point(&ss.profiles, cad_values::Vec2::new(1., y)).unwrap();
        let square = ss.profiles.iter().position(|p| p.area > 63.).unwrap();
        let indices = solidcraft_doc::profile_selection_indices(ss, &ProfileSel::DrawnMaterial).unwrap();
        assert_eq!(indices.len(), 1 + usize::from(inside));
        assert!(indices.contains(&square));
        assert_eq!(indices.contains(&disc), inside);
        let material = solidcraft_doc::select_profiles(ss, &ProfileSel::DrawnMaterial).unwrap();
        assert_eq!(material.len(), 1 + usize::from(inside));
        assert!(material.contains(&ss.profiles[square].region));
        assert_eq!(material.contains(&ss.profiles[disc].region), inside);
    }
}

fn start_curved_lens(s: &mut Session, heights: [f64; 2]) {
    run(s, "sketch.create", json!({"plane":"XY","name":"S"}));
    run(s, "sketch.rectangle.two_point", json!({"p0":[-4,-4],"p1":[4,4]}));
    for h in heights {
        run(s, "sketch.spline.control_point", json!({"points":[[0,0],[1,h],[2,0],[3,0]]}));
    }
}

#[test]
fn a_curve_pick_keeps_the_pieces_of_a_spline_hole_out() {
    // The thin lens can be the saved hole itself, or part of a larger hole
    // when the second spline is drawn later. Each cubic adds 3/4 of its height.
    for (second_added, hole_area) in [(false, 0.75 * (0.002525 - 0.0025)), (true, 3. + 0.75 * 0.002525)] {
        let mut s = crate::session();
        if second_added {
            run(&mut s, "sketch.create", json!({"plane":"XY","name":"S"}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0":[-4,-4],"p1":[4,4]}));
            run(&mut s, "sketch.spline.control_point", json!({"points":[[0,0],[1,0.002525],[2,0],[3,0]]}));
            run(&mut s, "sketch.line", json!({"points":[[3,0],[3,-1],[0,-1],[0,0]]}));
        } else {
            start_curved_lens(&mut s, [0.0025, 0.002525]);
        }
        run(&mut s, "sketch.finish", json!({}));
        let ss = &s.model.state().sketches[0];
        let square = ss.profiles.iter().position(|p| p.area > 60.).unwrap();
        let outline = ss.profiles[square].outer_curves.clone();
        let pick = solidcraft_doc::capture_curve_loops(ss, &[square], vec![outline], &[false]).unwrap();
        assert!(matches!(&pick, ProfileSel::Curves { holes, .. } if holes.len() == 1 && holes[0].len() == 1));
        run(&mut s, "sketch.edit", json!({"sketch":"S"}));
        if second_added {
            run(&mut s, "sketch.spline.control_point", json!({"points":[[0,0],[1,0.0025],[2,0],[3,0]]}));
        }
        run(&mut s, "sketch.line", json!({"points":[[0.84,-4],[0.84,4]]}));
        run(&mut s, "sketch.finish", json!({}));
        let ss = &s.model.state().sketches[0];
        let (pieces, _) = solidcraft_doc::profile_selection_for_edit(ss, &pick).unwrap();
        assert_eq!(pieces.len(), 2, "second spline added later: {second_added}");
        let area: f64 = pieces.iter().map(|&i| ss.profiles[i].area).sum();
        assert!((area - (64. - hole_area)).abs() < 1e-8, "{area}");
    }
}

#[test]
fn drawn_material_keeps_a_thin_spline_hole_when_the_chords_miss_it() {
    // Both cubics have x = 3t. Integrate 9 * 0.000025 * t(1-t)² up to
    // the end of the lens, or to t = 0.28 where the rectangle cuts it.
    for (split, expected) in [(false, 64. - 0.00001875), (true, 64. - 2. * (3.5 - 0.84) - 0.000005872944)] {
        let mut s = crate::session();
        start_curved_lens(&mut s, [0.0025, 0.002525]);
        if split {
            run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0.84,-1],"p1":[3.5,1]}));
        }
        run(&mut s, "sketch.finish", json!({}));
        let ss = &s.model.state().sketches[0];
        let square = ss.profiles.iter().position(|p| p.area > 58.).unwrap();
        for selection in [ProfileSel::DrawnMaterial, ProfileSel::DrawnMaterialFilled] {
            let material = solidcraft_doc::select_profiles(ss, &selection).unwrap();
            assert_eq!(material.len(), 1);
            assert!((material[0].area() - expected).abs() < 1e-8);
            assert_eq!(solidcraft_doc::profile_selection_indices(ss, &selection).unwrap(), [square]);
        }
    }
}

#[test]
fn drawn_material_can_locate_a_curved_lens_when_its_chords_miss_it() {
    let mut s = crate::session();
    start_curved_lens(&mut s, [0.023, 0.0231]);
    run(&mut s, "sketch.finish", json!({}));
    let ss = &s.model.state().sketches[0];
    let lens = ss.profiles.iter().find(|p| p.area < 0.001).unwrap();
    assert!(lens.interior_probe().is_some_and(|p| lens.contains(p)));
    let selection = ProfileSel::DrawnMaterial;
    let square = ss.profiles.iter().position(|p| p.area > 63.).unwrap();
    assert_eq!(solidcraft_doc::profile_selection_indices(ss, &selection).unwrap(), [square]);
    let material = solidcraft_doc::select_profiles(ss, &selection).unwrap();
    assert_eq!(material.len(), 1);
    assert!((material[0].area() - (64. - 0.000075)).abs() < 1e-8);

    // A circle at the midpoint between the two curves is an island.
    run(&mut s, "sketch.edit", json!({"sketch":"S"}));
    run(&mut s, "sketch.circle.center", json!({"center":[1.5,0.00864375],"radius":0.000008}));
    run(&mut s, "sketch.finish", json!({}));
    let ss = &s.model.state().sketches[0];
    let lens = ss.profiles.iter().find(|p| p.region.outer.segs.len() == 2).unwrap();
    assert_eq!(lens.region.holes.len(), 1);
    assert!(lens.interior_probe().is_some_and(|p| lens.contains(p)));
    let material = solidcraft_doc::select_profiles(ss, &selection).unwrap();
    assert_eq!(material.len(), 2);
    assert!(!material.contains(&lens.region));

    run(&mut s, "sketch.create", json!({"plane":"XY","name":"P"}));
    let refs = ["s1", "s2", "c1"].map(|curve| json!({"sketch":"S","curve":curve}));
    run(&mut s, "sketch.project", json!({"refs":refs,"construction":false}));
    run(&mut s, "sketch.circle.center", json!({"center":[-30,15],"radius":2}));
    run(&mut s, "sketch.finish", json!({}));
    let ss = &s.model.state().sketches[1];
    let disc = ss.profiles.iter().position(|p| p.area > 12.).unwrap();
    assert_eq!(solidcraft_doc::profile_selection_indices(ss, &selection).unwrap(), [disc]);
    assert_eq!(solidcraft_doc::select_profiles(ss, &selection).unwrap(), [ss.profiles[disc].region.clone()]);
}

#[test]
fn holes_on_the_midline_of_a_curved_lens_do_not_block_drawn_material() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length":100,"width":100,"height":10,"corner":[-50,-50,-10]}));
    start_curved_lens(&mut s, [0.023, 0.0231]);
    // At x = 3t the two curves have y = 3h t(1-t)². Even at t = 3/4
    // the half gap is 0.00000703125, greater than the circle radius.
    for t in [0.25, 0.5, 0.75] {
        let center = [3. * t, 3. * 0.02305 * t * (1. - t) * (1. - t)];
        run(&mut s, "sketch.circle.center", json!({"center":center,"radius":0.000004}));
    }
    run(&mut s, "sketch.finish", json!({}));
    let ss = &s.model.state().sketches[0];
    let lens = ss.profiles.iter().find(|p| p.region.outer.segs.len() == 2).unwrap();
    assert_eq!(lens.region.holes.len(), 3);
    assert!(lens.interior_probe().is_some_and(|p| lens.contains(p)));
    let selection = ProfileSel::DrawnMaterial;
    let material = solidcraft_doc::select_profiles(ss, &selection).unwrap();
    assert_eq!(material.len(), 4);
    assert!(!material.contains(&lens.region));

    run(&mut s, "sketch.create", json!({"plane":"XY","name":"P"}));
    let refs = ["s1", "s2", "c1", "c2", "c3"].map(|curve| json!({"sketch":"S","curve":curve}));
    run(&mut s, "sketch.project", json!({"refs":refs,"construction":false}));
    run(&mut s, "sketch.circle.center", json!({"center":[-30,15],"radius":2}));
    run(&mut s, "sketch.finish", json!({}));
    let ss = &s.model.state().sketches[1];
    let projected = ss.profiles.iter().find(|p| p.region.outer.segs.len() == 2).unwrap();
    assert_eq!(projected.region.holes.len(), 3);
    cut_only_the_drawn_disc(&mut s);
}

#[test]
fn a_line_across_a_projected_lens_does_not_block_the_drawn_disc() {
    for heights in [[0.023, 0.0231], [0.0025, 0.002525]] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length":100,"width":100,"height":10,"corner":[-50,-50,-10]}));
        start_curved_lens(&mut s, heights);
        run(&mut s, "sketch.line", json!({"points":[[0.84,-1],[0.84,1]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sketch.create", json!({"plane":"XY","name":"P"}));
        let refs = ["s1", "s2", "l5"].map(|curve| json!({"sketch":"S","curve":curve}));
        run(&mut s, "sketch.project", json!({"refs":refs,"construction":false}));
        run(&mut s, "sketch.circle.center", json!({"center":[-30,15],"radius":2}));
        run(&mut s, "sketch.finish", json!({}));
        let sketches = &s.model.state().sketches;
        for ss in [&sketches[0], &sketches[1]] {
            let parts: Vec<_> = ss.profiles.iter().filter(|p| p.region.outer.segs.len() == 3).collect();
            assert_eq!(parts.len(), 2);
            assert!(parts.iter().all(|p| p.interior_probe().is_some_and(|q| p.contains(q))));
            // Integrate the gap 3t(1-t)² times the height difference over x = 3t.
            let area = 0.75 * (heights[1] - heights[0]);
            assert!((parts.iter().map(|p| p.area).sum::<f64>() - area).abs() < 1e-8);
        }
        cut_only_the_drawn_disc(&mut s);
    }
}

fn cut_only_the_drawn_disc(s: &mut Session) {
    let selection = ProfileSel::DrawnMaterial;
    let ss = &s.model.state().sketches[1];
    let disc = ss.profiles.iter().position(|p| p.area > 12.).unwrap();
    assert_eq!(solidcraft_doc::profile_selection_indices(ss, &selection).unwrap(), [disc]);
    assert_eq!(solidcraft_doc::select_profiles(ss, &selection).unwrap(), [ss.profiles[disc].region.clone()]);
    let cut = json!({"sketch":"P","profiles":{"type":"drawn_material"},"distance":2,"direction":"negative","operation":"cut"});
    run(s, "solid.extrude", cut);
    let measured = run(s, "inspect.measure", json!({}));
    assert!((measured["total"]["volume_mm3"].as_f64().unwrap() - (100_000. - 8. * std::f64::consts::PI)).abs() < 1e-6);
}

#[test]
fn a_saved_cut_does_not_move_across_a_divider_when_the_splines_cannot_be_resolved() {
    let mut s = plate_with_crossing_splines(false, true, 8.);
    run(&mut s, "sketch.line", json!({"points": [[6, 18], [14, 18]]}));
    run(&mut s, "sketch.finish", json!({}));
    let id = s.model.state().sketches[0].feature;
    run(&mut s, "solid.extrude", cut_at([10., 15.]));
    assert_eq!(last_error(&s), None);
    assert_eq!(saved_loop(&s).len(), 5);
    let sk = s.doc_mut().sketch_mut(id).unwrap();
    bring_splines_together(sk);
    s.refresh();
    let reopened = crate::session_new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
    for session in [&s, &reopened] {
        let err = last_error(session).expect("the saved boundary is missing");
        assert!(err.contains("no profile of S is bounded by exactly"), "{err}");
        let st = session.model.state();
        assert!(st.sketches[0].profiles.iter().any(|p| p.contains(cad_values::Vec2::new(10., 22.))));
        let body = &st.bodies[0].body;
        assert_eq!(body.classify_point(cad_values::Vec3::new(10., 22., -1.)).unwrap(), solidcraft_kernel::PointClass::Inside);
    }
}

#[test]
fn replacing_one_spline_cannot_move_a_saved_cut_across_a_divider() {
    let mut s = plate_with_crossing_splines(false, true, 8.);
    run(&mut s, "sketch.line", json!({"points": [[6, 18], [14, 18]]}));
    run(&mut s, "sketch.finish", json!({}));
    let id = s.model.state().sketches[0].feature;
    run(&mut s, "solid.extrude", cut_at([10., 15.]));
    assert_eq!(saved_loop(&s).len(), 5);
    run(&mut s, "sketch.edit", json!({"sketch":"S"}));
    run(&mut s, "sketch.delete", json!({"entities":["s1"]}));
    run(&mut s, "sketch.spline.control_point", json!({"points":[[0,0],[8,5],[14,0],[20,0]]}));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(last_error(&s), None);
    let measured = run(&mut s, "inspect.measure", json!({}));
    let area = 300. - 25.5 - 0.493_570_545_558_63 - 8. * 12. / 2.;
    assert!((measured["total"]["volume_mm3"].as_f64().unwrap() - (100_000. - 2. * area)).abs() < 1e-4);
    bring_splines_together(s.doc_mut().sketch_mut(id).unwrap());
    check_saved_cut_stops(&mut s, "no profile of S is bounded by exactly");
}

#[test]
fn trimming_a_side_of_a_spline_cut_can_extend_its_outline() {
    let mut s = plate_with_crossing_splines(false, true, 8.);
    run(&mut s, "sketch.line", json!({"points":[[6,18],[14,18]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", cut_at([10., 15.]));
    let original = exact_volumes(&s)[0];
    run(&mut s, "sketch.edit", json!({"sketch":"S"}));
    run(&mut s, "sketch.line", json!({"points":[[18,6],[19,6],[17,12],[16,12]]}));
    run(&mut s, "sketch.trim", json!({"curve":"right","at":[17,9]}));
    run(&mut s, "sketch.finish", json!({}));
    // A strip 1 mm wide and 6 mm high joins the cut, which is 2 mm deep.
    let reopened = crate::session_new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
    for plate in [&s, &reopened] {
        assert_eq!(last_error(plate), None);
        assert!((original - exact_volumes(plate)[0] - 12.).abs() < 1e-6);
        let ss = &plate.model.state().sketches[0];
        assert!(!solidcraft_doc::profile_selection_for_edit(ss, &extrude_kind(plate)).unwrap().1);
    }
}

#[test]
fn redrawing_a_side_keeps_the_cut_only_while_the_splines_resolve() {
    for collapse in [false, true] {
        let mut s = plate_with_crossing_splines(false, true, 8.);
        run(&mut s, "sketch.delete", json!({"entities": ["right"]}));
        run(&mut s, "sketch.line", json!({"points": [[20, 0], [16, 12], [10, 30]], "ids": ["lower", "upper"]}));
        run(&mut s, "sketch.line", json!({"points": [[6, 18], [14, 18]]}));
        run(&mut s, "sketch.finish", json!({}));
        let id = s.model.state().sketches[0].feature;
        run(&mut s, "solid.extrude", cut_at([10., 15.]));
        assert_eq!(last_error(&s), None);
        // The triangle above the divider shares exactly three of the six IDs.
        assert_eq!(saved_loop(&s).len(), 6);
        let sk = s.doc_mut().sketch_mut(id).unwrap();
        let lower = sk.curves.iter().position(|c| c.id == "lower").unwrap();
        sk.remove_curves(&[lower]);
        sk.add_line(cad_values::Vec2::new(20., 0.), cad_values::Vec2::new(16., 12.), None, None, None).unwrap();
        if collapse {
            bring_splines_together(sk);
        }
        s.refresh();
        let mut reopened = crate::session_new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
        for session in [&mut s, &mut reopened] {
            assert_eq!(last_error(session).is_some(), collapse);
            if !collapse {
                let ss = &session.model.state().sketches[0];
                assert!(!solidcraft_doc::profile_selection_for_edit(ss, &extrude_kind(session)).unwrap().1);
            }
            let measured = run(session, "inspect.measure", json!({}));
            let area = if collapse { 0. } else { 300. - 25.5 - 0.493_570_545_558_63 - 8. * 12. / 2. };
            assert!((measured["total"]["volume_mm3"].as_f64().unwrap() - (100_000. - 2. * area)).abs() < 1e-4);
            let body = &session.model.state().bodies[0].body;
            assert_eq!(body.classify_point(cad_values::Vec3::new(10., 22., -1.)).unwrap(), solidcraft_kernel::PointClass::Inside);
        }
    }
}

#[test]
fn an_unresolved_spline_boundary_does_not_cut_the_square() {
    // At t = 7/8 the first pick lies on the upper cubic. In the other
    // sketches neither the region nor its enclosing square is safe to cut.
    for (control, square, pick) in [
        (8., true, [17.74609375, 0.205078125]),
        (CLOSE_CONTROL, true, [10., 15.]),
        (CLOSE_CONTROL, true, [-20., 15.]),
        (CLOSE_CONTROL, false, [10., 15.]),
    ] {
        let mut s = plate_with_crossing_splines(false, square, control);
        run(&mut s, "sketch.finish", json!({}));
        let sketch = &s.model.state().sketches[0];
        let reason = if square {
            assert!(sketch.profiles.iter().any(|p| p.area > 6000.));
            "unknown profile"
        } else {
            assert!(sketch.profiles.is_empty());
            "S has 0 profiles"
        };
        assert!(solidcraft_sketch::profile_at_point(&sketch.profiles, cad_values::Vec2::new(pick[0], pick[1])).is_none());
        let err = s.execute("solid.extrude", &cut_at(pick)).unwrap_err();
        assert!(err.to_string().contains(reason), "{err}");
        let measured = run(&mut s, "inspect.measure", json!({}));
        assert!((measured["total"]["volume_mm3"].as_f64().unwrap() - 100_000.).abs() < 1e-6);
    }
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
        *profiles = ProfileSel::Curves { loops: vec![spans_saved], sides: Vec::new(), holes: Vec::new() };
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
            *profiles = ProfileSel::Curves { loops: vec![saved], sides: Vec::new(), holes: Vec::new() };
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

    // A spline side belongs to a curve pick only. Refuse an edit that would
    // leave the stored sided_curves selection unreadable.
    let before = s.doc.to_json();
    let mut invalid = json!({"type":"sided_curves","loops":[sided]});
    for flag in [true, false] {
        invalid["loops"][0][0]["spline"] = json!(flag);
        assert!(s.execute("timeline.edit", &json!({"feature":"Pad","set":{"profiles":invalid}})).is_err());
        assert_eq!(s.doc.to_json(), before);
    }
    solidcraft_doc::format::read(&before).unwrap();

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
        &ProfileSel::Curves { loops: vec![vec!["a1".into(), "a2".into(), "a3".into(), "a4".into()]], sides: Vec::new(), holes: Vec::new() },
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
/// entries is saved as that entry is saved alone in a list of its form.
#[test]
fn a_mixed_profiles_list_is_saved_as_the_list_of_one_form() {
    let alone = |profiles: Value| {
        let mut s = two_squares();
        run(&mut s, "solid.extrude", json!({"sketch": "Pair", "profiles": profiles, "distance": 5}));
        extrude_kind(&s)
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
fn twin_sketch(r: &str, projection_x: Option<f64>) -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "r", "expression": r}));
    if let Some(x) = projection_x {
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Ref"}));
        run(&mut s, "sketch.line", json!({"points": [[x, 5], [x, 15]]}));
        run(&mut s, "sketch.finish", json!({}));
    }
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
    if projection_x.is_some() {
        run(&mut s, "sketch.project", json!({"refs": [{"sketch": "Ref", "curve": "l1"}], "construction": false}));
    }
    run(&mut s, "sketch.finish", json!({}));
    s
}

/// The region inside the ellipse of [`twin_sketch`].
const ELLIPSE_PICK: [f64; 2] = [30.0, 10.0];

/// Halves of the lens (the first two) and of the lower crescent (the last two) of [`twin_sketch`].
const TWIN_PICKS: [[f64; 2]; 4] = [[-1.26, 19.7], [1.26, 19.7], [-0.5, 16.5], [0.5, 16.5]];

#[test]
fn a_projection_that_adds_no_regions_keeps_the_points_in_pick_order() {
    // The projection misses all profiles or divides the ellipse into two
    // regions that the user already picked. Neither case adds a region.
    for (x, mut picks) in [(60., vec![ELLIPSE_PICK]), (30., vec![[29., 10.], [31., 10.]])] {
        let mut s = twin_sketch("3.04 mm", Some(x));
        picks.extend(TWIN_PICKS.into_iter().rev());
        let profiles: Vec<_> = picks.iter().map(|point| json!({"point": point})).collect();
        run(&mut s, "solid.extrude", json!({"sketch": "s", "profiles": profiles, "distance": 2}));
        let points = picks.into_iter().map(|[x, y]| cad_values::Vec2::new(x, y)).collect();
        assert_eq!(extrude_kind(&s), ProfileSel::Points { points });

        // The fixed line no longer divides the lens. The two points in it now
        // select one region. Together the picks cover the lower circle and the ellipse.
        let mut reopened = crate::session_new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
        for session in [&mut s, &mut reopened] {
            run(session, "parameters.change", json!({"name": "r", "expression": "3.45 mm"}));
            assert_eq!(last_error(session), None);
            let expected = 2. * std::f64::consts::PI * (3.45 * 3.45 + 4. * 3.);
            let volume = exact_volumes(session).iter().sum::<f64>();
            assert!((volume - expected).abs() < 1e-8, "{volume}");
        }
    }
}

/// Mirror twins picked by a mixed list (an index beside points) are still the regions under
/// those picks after a parameter change renumbers the regions: the points are kept as a list of
/// points keeps them (#22390, by the sides of their curves since #35324), not turned into region
/// numbers that name other regions.
#[test]
fn twin_regions_picked_by_a_mixed_list_follow_a_change_of_the_regions() {
    let mixed = |r: &str| {
        let mut s = twin_sketch(r, None);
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
        let mut s = twin_sketch(r, None);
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
