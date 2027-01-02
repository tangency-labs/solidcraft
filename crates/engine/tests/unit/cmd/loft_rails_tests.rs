//! Guide rails through the loft commands (#201): solid.loft and surface.loft with a rail,
//! scaling or stretching, checked against analytic values; editing, naming, saving and hostile
//! values.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cad_geom::det::DetMath;
use cad_values::Vec3;
use std::f64::consts::PI;

use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_doc::FeatureKind;
use solidcraft_geom::Vec3Geom;

use crate::Session;

fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

/// The arc rail's radius (chord 40, bulging 5) and where its centre sits off the Z axis: the
/// rail is at x = r(z) = C + √(R² − (z − 20)²), from 10 at both ends to 15 halfway. (The sketch
/// hands the arc on as chords within 0.01 mm, hence the 2e-3 on the measures.)
const R: f64 = 42.5;
const C: f64 = 15.0 - R;

/// ∫ √(R² − u²) du over the rail's height (u from −20 to 20).
fn root_integral() -> f64 {
    20.0 * (R * R - 400.0).sqrt() + R * R * (20.0 / R).det_asin()
}

/// Circles `Base` (z = 0) and `Top` (z = 40) of radius 10, lines `Low` and `High` across them
/// from x = −10 to 10, rings `RingLow` and `RingHigh` (radius 10 round a hole of 5) there, and
/// in `Rail` on XZ the arc `arc` from (10, 0, 0) to (10, 0, 40) bulging out to x = 15 halfway,
/// and a straight `short` one that stops at z = 30.
fn setup() -> Session {
    let mut s = crate::session();
    for (name, z) in [("Base", 0), ("Top", 40)] {
        run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10, "id": "c"}));
        run(&mut s, "sketch.finish", json!({}));
    }
    for (name, z) in [("Low", 0), ("High", 40)] {
        run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        run(&mut s, "sketch.line", json!({"points": [[-10, 0], [10, 0]], "ids": ["l"]}));
        run(&mut s, "sketch.finish", json!({}));
    }
    for (name, z) in [("RingLow", 0), ("RingHigh", 40)] {
        run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5}));
        run(&mut s, "sketch.finish", json!({}));
    }
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Rail"}));
    // The XZ sketch's y runs down world Z.
    run(&mut s, "sketch.arc.three_point", json!({"start": [10, 0], "end": [10, -40], "through": [15, -20], "id": "arc"}));
    run(&mut s, "sketch.line", json!({"points": [[-10, 0], [-10, -30]], "ids": ["short"]}));
    run(&mut s, "sketch.finish", json!({}));
    s
}

fn measure(s: &Session, body: &str) -> solidcraft_kernel::BodyMeasure {
    solidcraft_kernel::measure(&s.world_state().unwrap().body(body).unwrap().body).unwrap()
}

fn loft(s: &mut Session, body: &str, extra: Value) -> Result<Value, String> {
    let mut p = json!({"sections": [{"sketch": "Base"}, {"sketch": "Top"}], "operation": "new", "body_name": body});
    p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    s.execute("solid.loft", &p).map_err(|e| e.to_string())
}

fn face_names(s: &mut Session, body: &str) -> Vec<String> {
    let f = run(s, "model.faces", json!({ "body": body }));
    let mut n: Vec<String> = f["faces"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| x["name"].as_str())
        .map(|x| x.split_once(':').map_or(x, |(_, rest)| rest).to_string())
        .collect();
    n.sort();
    n
}

/// The arc rail turns the loft between the circles into the arc's solid of revolution
/// (π∫r² dz); its faces keep the plain loft's names; the rail is saved with the feature; and
/// switching the fit to stretch is an edit (the circles then widen only toward the rail, into
/// ellipses π · 10 · r).
#[test]
fn a_rail_turns_a_loft_into_its_solid_of_revolution_and_stretching_is_an_edit() {
    let mut s = setup();
    let rail = json!([{"sketch": "Rail", "curves": ["arc"]}]);
    loft(&mut s, "Plain", json!({})).unwrap();
    loft(&mut s, "Vase", json!({"rails": rail, "name": "Railed"})).unwrap();
    let volume = PI * (40.0 * C * C + 2.0 * C * root_integral() + 40.0 * R * R - 2.0 * 8000.0 / 3.0);
    let m = measure(&s, "Vase");
    assert!((m.volume - volume).abs() < 2e-3 * volume, "volume {} vs {volume}", m.volume);
    assert!((m.bbox.max.x - 15.0).abs() < 1e-2, "{:?}", m.bbox);
    assert_eq!(face_names(&mut s, "Plain"), face_names(&mut s, "Vase"));

    let doc = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    let reopened = crate::session_new(doc);
    assert!((measure(&reopened, "Vase").volume - m.volume).abs() < 1e-9 * volume);

    run(&mut s, "timeline.edit", json!({"feature": "Railed", "set": {"rail_fit": "stretch"}}));
    let stretched = measure(&s, "Vase");
    let elliptic = 10.0 * PI * (40.0 * C + root_integral());
    assert!((stretched.volume - elliptic).abs() < 2e-3 * elliptic, "stretched {} vs {elliptic}", stretched.volume);
    assert!((stretched.bbox.max.y - 10.0).abs() < 1e-3, "{:?}", stretched.bbox);
}

/// A loft that follows a rail takes no end angle or strength (#16528): it is refused with the
/// sentence that says what to change, and nothing is built.
#[test]
fn a_railed_loft_refuses_an_end_angle() {
    let mut s = setup();
    let rail = json!([{"sketch": "Rail", "curves": ["arc"]}]);
    let e = loft(&mut s, "Vase", json!({"rails": rail, "leave": [{"angle": 10}, null]})).unwrap_err();
    assert!(e.contains("takes no end angle or strength: remove the rails"), "{e}");
    assert!(s.model.state().bodies.is_empty());
}

/// A sheet lofted between the two lines with the arc rail from one end: the lines between grow
/// about their middles, 2r long; area 2∫r dz.
#[test]
fn a_surface_loft_follows_its_rail() {
    let mut s = setup();
    run(
        &mut s,
        "surface.loft",
        json!({"sections": [{"sketch": "Low", "curves": ["l"]}, {"sketch": "High", "curves": ["l"]}], "rails": [{"sketch": "Rail", "curves": ["arc"]}], "body_name": "Sail"}),
    );
    let m = measure(&s, "Sail");
    let area = 2.0 * (40.0 * C + root_integral());
    assert!((m.area - area).abs() < 2e-3 * area, "area {} vs {area}", m.area);
    assert!((m.bbox.min.x + 15.0).abs() < 1e-2, "{:?}", m.bbox);
}

/// A hull sheet from a keel (vertical) to a sheer (level) along a transom and a stem (#12031): the
/// keel's sketch facing −Y or +Y draws the same curve, and the loft is the same either way. The
/// stations between the two sections, at 90° to each other, used to turn with the keel's sketch.
#[test]
fn a_sections_sketch_facing_does_not_change_a_railed_loft() {
    let hull = |keel_plane: Value, dip: f64| {
        let mut s = crate::session();
        let sketch = |s: &mut Session, name: &str, plane: Value, cmd: &str, p: Value| {
            run(s, "sketch.create", json!({"name": name, "plane": plane}));
            run(s, cmd, p);
            run(s, "sketch.finish", json!({}));
        };
        let at = |o: [i32; 3], x: [i32; 3], y: [i32; 3]| json!({"origin": o, "x_dir": x, "y_dir": y});
        sketch(&mut s, "Keel", keel_plane, "sketch.spline.fit_point", json!({"points": [[20, 0], [131, dip], [250, 0]]}));
        sketch(&mut s, "Sheer", at([0, 0, 20], [1, 0, 0], [0, 1, 0]), "sketch.spline.fit_point", json!({"points": [[250, 42], [177, 50], [20, 0]]}));
        sketch(
            &mut s,
            "Transom",
            at([250, 0, 0], [0, 1, 0], [0, 0, 1]),
            "sketch.spline.fit_point",
            json!({"points": [[0, 0], [40.5, 12.3], [42, 20]]}),
        );
        // The XZ sketch's y runs down world Z.
        sketch(&mut s, "Stem", json!("XZ"), "sketch.line", json!({"points": [[20, 0], [20, -20]]}));
        let p = json!({"sections": [{"sketch": "Keel", "curves": ["s1"]}, {"sketch": "Sheer", "curves": ["s1"]}],
            "rails": [{"sketch": "Transom", "curves": ["s1"]}, {"sketch": "Stem", "curves": ["l1"]}], "body_name": "Hull"});
        s.execute("surface.loft", &p).map_err(|e| e.to_string())?;
        Ok::<_, String>(measure(&s, "Hull"))
    };
    let up = hull(json!("XZ"), 19.0).unwrap();
    let down = hull(json!({"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}), -19.0).unwrap();
    assert!((up.area - down.area).abs() < 1e-6 * up.area, "area {} vs {}", down.area, up.area);
    assert!((up.bbox.min.z + 19.0).abs() < 0.1 && (up.bbox.max.z - 20.0).abs() < 1e-6, "{:?}", up.bbox);
    assert!(up.bbox.min.dist(down.bbox.min) < 1e-6 && up.bbox.max.dist(down.bbox.max) < 1e-6, "{:?} vs {:?}", down.bbox, up.bbox);
}

/// A quarter turn about the Z axis (#17580): a quadrilateral beside the axis and the same one
/// turned a quarter turn round it, its sketch facing back against the turn. The second section
/// used to be wound the other way round from the first, so the stations twisted through
/// themselves (two rails "came together", one left the loft without volume); and a rail of
/// curves that close into a ring was followed the long way round from one section to the next.
/// Two rails, round the axis through the quadrilateral's two nearest corners, the outer one three
/// arcs listed out of order, now stretch the stations into the solid of revolution: π/2 · the
/// quadrilateral's first moment about the axis (Pappus), to the skin's accuracy through its
/// stations. The closed outline of the face its bottom edge sweeps (the arcs and the two edges)
/// is followed from where it leaves the first section, along the inner arc.
#[test]
fn a_loft_through_a_quarter_turn_follows_rails_of_several_curves() {
    let mut s = crate::session();
    // The same quadrilateral either side, its x the distance from the Z axis.
    let start = [[2, 0], [5, 0], [25, 8], [25, 10]];
    let end = [[-2, 0], [-5, 0], [-25, 8], [-25, 10]];
    for (name, x_dir, points) in [("Start", [-1, 0, 0], start), ("End", [0, -1, 0], end)] {
        run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": [0, 0, 0], "x_dir": x_dir, "y_dir": [0, 0, 1]}}));
        run(&mut s, "sketch.line", json!({"points": points, "infer": false, "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
    }
    run(&mut s, "sketch.create", json!({"name": "Rail", "plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    // Arcs round the origin: radius 5 from 90° to 180° in three pieces of 30° (cos 30° · 5 =
    // 4.330127018922193), and radius 2 whole.
    let h = 4.330127018922193;
    for (id, start, end) in
        [("o1", [0.0, 5.0], [-2.5, h]), ("o2", [-2.5, h], [-h, 2.5]), ("o3", [-h, 2.5], [-5.0, 0.0]), ("i", [0.0, 2.0], [-2.0, 0.0])]
    {
        run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": start, "end": end, "id": id}));
    }
    run(&mut s, "sketch.line", json!({"points": [[-5, 0], [-2, 0]], "infer": false, "ids": ["s"]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 2], [0, 5]], "infer": false, "ids": ["e"]}));
    run(&mut s, "sketch.finish", json!({}));
    let rail = |curves: &[&str]| json!({"sketch": "Rail", "curves": curves});
    let mut loft = |body: &str, rails: Value, fit: &str| {
        let p = json!({"sections": [{"sketch": "Start"}, {"sketch": "End"}], "rails": rails, "rail_fit": fit, "operation": "new", "body_name": body});
        s.execute("solid.loft", &p).unwrap_or_else(|e| panic!("{body}: {e}"));
    };
    loft("Turned", json!([rail(&["o2", "o1", "o3"]), rail(&["i"])]), "stretch");
    loft("Inner", json!([rail(&["i"])]), "scale");
    loft("Outline", json!([rail(&["o1", "o2", "o3", "s", "i", "e"])]), "scale");
    // Pappus: the quadrilateral's area is 35 and its centroid 316/21 from the axis, so its
    // first moment is 1580/3 and a quarter turn sweeps π/2 · 1580/3 = 790π/3.
    let revolved = 790.0 * PI / 3.0;
    let turned = measure(&s, "Turned");
    assert!((turned.volume - revolved).abs() < 2e-3 * revolved, "volume {} vs {revolved}", turned.volume);
    assert!((turned.bbox.max.y - 25.0).abs() < 1e-6 && (turned.bbox.min.x + 25.0).abs() < 1e-6, "{:?}", turned.bbox);
    let (inner, outline) = (measure(&s, "Inner").volume, measure(&s, "Outline").volume);
    assert!(inner > 0.0 && (outline - inner).abs() < 1e-9 * inner, "the outline's loft {outline} vs the inner arc's {inner}");
}

/// Hostile rails are refused with an error and leave the design as it was.
#[test]
fn hostile_rails_are_refused() {
    let mut s = setup();
    let before = s.doc.features.len();
    let rail = json!([{"sketch": "Rail", "curves": ["arc"]}]);
    for bad in [
        json!({"rails": "arc"}),
        json!({"rails": []}),
        json!({"rails": [{"sketch": "Rail", "curves": ["arc"]}, {"sketch": "Rail", "curves": ["arc"]}, {"sketch": "Rail", "curves": ["arc"]}]}),
        json!({"rails": [{"sketch": "Rail", "curves": []}]}),
        // A loft has no path whose sketch a rail could default to.
        json!({"rails": [{"curves": ["arc"]}]}),
        json!({"rails": [{"sketch": "Rail", "curves": ["nope"]}]}),
        json!({"rails": [{"sketch": "Nowhere", "curves": ["arc"]}]}),
        json!({"rails": rail, "rail_fit": "wobble"}),
        // A rail that stops short of the top section.
        json!({"rails": [{"sketch": "Rail", "curves": ["short"]}]}),
        // Two rails meeting the sections at one point.
        json!({"rails": [{"sketch": "Rail", "curves": ["arc"]}, {"sketch": "Rail", "curves": ["arc"]}]}),
    ] {
        assert!(loft(&mut s, "Bad", bad.clone()).is_err(), "{bad}");
        let mut p = json!({"sections": [{"sketch": "Low", "curves": ["l"]}, {"sketch": "High", "curves": ["l"]}]});
        p.as_object_mut().unwrap().extend(bad.as_object().unwrap().clone());
        assert!(s.execute("surface.loft", &p).is_err(), "surface {bad}");
    }
    // A loft to a point whose rail stops short of the apex (the arc's top end, 40 up).
    let apex =
        json!({"sections": [{"sketch": "Base"}, {"sketch": "Rail", "point": "arc.start"}], "rails": [{"sketch": "Rail", "curves": ["short"]}]});
    assert!(s.execute("solid.loft", &apex).is_err());
    // Rings (a circle with a hole) loft without rails, not with them yet.
    let ring = |name: &str| json!({"sketch": name, "profiles": [{"point": [7.5, 0]}]});
    let rings = json!({"sections": [ring("RingLow"), ring("RingHigh")], "operation": "new", "rails": rail});
    let refused = s.execute("solid.loft", &rings).unwrap_err().to_string();
    assert!(refused.contains("not supported yet") && refused.contains("holes"), "{refused}");
    let g1 =
        json!({"sections": [{"sketch": "Low", "curves": ["l"]}, {"sketch": "High", "curves": ["l"]}], "rails": rail, "continuity": ["g1", "g0"]});
    let refused = s.execute("surface.loft", &g1).unwrap_err().to_string();
    assert!(refused.contains("Section 1: G1 and G2 need an open edge of a surface"), "{refused}");
    assert_eq!(s.doc.features.len(), before, "nothing was added");
}

/// To [`setup`]'s sketches, `Tip`: the point `apex` 40 above the circles' centre; and `Spine` on
/// XZ: the line `side` from the circle at x = 10 straight to the apex, and the arc `bow` from the
/// circle at x = −10 to the apex bulging out through (−9, 0, 20).
fn apex_sketches(s: &mut Session) {
    run(s, "sketch.create", json!({"name": "Tip", "plane": {"origin": [0, 0, 40], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    run(s, "sketch.point", json!({"point": [0, 0], "id": "apex"}));
    run(s, "sketch.finish", json!({}));
    run(s, "sketch.create", json!({"plane": "XZ", "name": "Spine"}));
    // The XZ sketch's y runs down world Z.
    run(s, "sketch.line", json!({"points": [[10, 0], [0, -40]], "ids": ["side"]}));
    run(s, "sketch.arc.three_point", json!({"start": [-10, 0], "end": [0, -40], "through": [-9, -20], "id": "bow"}));
    run(s, "sketch.finish", json!({}));
}

/// A circle lofted to a sketch point along a rail (#20985): a straight rail from the circle to the
/// apex gives the cone, π · 10² · 40 / 3, named as the loft to the point without the rail, and the
/// rail is saved with it; an arc rail bulging out makes a fuller solid that still ends at the apex.
#[test]
fn a_loft_to_a_point_follows_its_rail() {
    let mut s = setup();
    apex_sketches(&mut s);
    let to_point = |rails: Value, body: &str| json!({"sections": [{"sketch": "Base"}, {"sketch": "Tip", "point": "apex"}], "operation": "new", "body_name": body, "rails": rails});
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Base"}, {"sketch": "Tip", "point": "apex"}], "operation": "new", "body_name": "Cone"}));
    run(&mut s, "solid.loft", to_point(json!([{"sketch": "Spine", "curves": ["side"]}]), "Railed"));
    let cone = PI * 100.0 * 40.0 / 3.0;
    let m = measure(&s, "Railed");
    assert!((m.volume - cone).abs() < 1e-4 * cone, "volume {} vs {cone}", m.volume);
    assert!((m.bbox.max.z - 40.0).abs() < 1e-6, "{:?}", m.bbox);
    assert_eq!(face_names(&mut s, "Cone"), face_names(&mut s, "Railed"));
    let reopened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!((measure(&reopened, "Railed").volume - m.volume).abs() < 1e-9 * cone);

    run(&mut s, "solid.loft", to_point(json!([{"sketch": "Spine", "curves": ["bow"]}]), "Bowed"));
    let bowed = measure(&s, "Bowed");
    assert!(bowed.volume > cone && bowed.volume < PI * 100.0 * 40.0, "volume {} between {cone} and the cylinder", bowed.volume);
    assert!((bowed.bbox.max.z - 40.0).abs() < 1e-6 && bowed.bbox.min.x < -10.0 + 1e-3, "{:?}", bowed.bbox);
}

/// The railed loft to a point (#20985) given apex first is the same cone; as a cut it takes the
/// cone out of a box round it (30 × 30 × 45 less π · 10² · 40 / 3); joined to a block under its
/// base it adds the cone to it (30 × 30 × 5 plus the cone).
#[test]
fn a_railed_loft_to_a_point_cuts_joins_and_takes_its_sections_either_way_round() {
    let cone = PI * 100.0 * 40.0 / 3.0;
    let rails = json!([{"sketch": "Spine", "curves": ["side"]}]);
    let apex_first = json!([{"sketch": "Tip", "point": "apex"}, {"sketch": "Base"}]);
    let mut s = setup();
    apex_sketches(&mut s);
    run(&mut s, "solid.loft", json!({"sections": apex_first, "operation": "new", "body_name": "Flipped", "rails": rails}));
    let v = measure(&s, "Flipped").volume;
    assert!((v - cone).abs() < 1e-4 * cone, "apex first: volume {v} vs {cone}");

    for (op, corner, height, want) in [("cut", 0.0, 45.0, 30.0 * 30.0 * 45.0 - cone), ("join", -5.0, 5.0, 30.0 * 30.0 * 5.0 + cone)] {
        let mut s = setup();
        apex_sketches(&mut s);
        run(&mut s, "solid.box", json!({"corner": [-15, -15, corner], "length": 30, "width": 30, "height": height, "body_name": "Stock"}));
        run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Base"}, {"sketch": "Tip", "point": "apex"}], "operation": op, "rails": rails}));
        let v = measure(&s, "Stock").volume;
        assert!((v - want).abs() < 1e-4 * want, "{op}: volume {v} vs {want}");
    }
}

/// A circle lofted to a sketch point along three and along four straight 3D-sketch rails from the
/// circle to the apex is the cone, π · 10² · 40 / 3 (more than two rails were refused).
#[test]
fn a_loft_to_a_point_follows_three_or_four_rails() {
    let cone = PI * 100.0 * 40.0 / 3.0;
    for n in [3, 4] {
        let mut s = setup();
        apex_sketches(&mut s);
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rails3d"}));
        run(&mut s, "sketch.options", json!({"sketch_3d": true}));
        let rails: Vec<Value> = (0..n)
            .map(|k| {
                let a = f64::from(k) * 2.0 * PI / f64::from(n);
                let pts: Vec<[f64; 3]> =
                    (0..=2).map(|i| f64::from(i) / 2.0).map(|f| [10.0 * (1.0 - f) * a.det_cos(), 10.0 * (1.0 - f) * a.det_sin(), 40.0 * f]).collect();
                let id = run(&mut s, "sketch.spline3d", json!({ "points": pts }))["curves"][0].as_str().unwrap().to_string();
                json!({"sketch": "Rails3d", "curves": [id]})
            })
            .collect();
        run(&mut s, "sketch.finish", json!({}));
        run(
            &mut s,
            "solid.loft",
            json!({"sections": [{"sketch": "Base"}, {"sketch": "Tip", "point": "apex"}], "operation": "new", "body_name": "Railed", "rails": rails}),
        );
        let m = measure(&s, "Railed");
        assert!((m.volume - cone).abs() < 1e-3 * cone, "{n} rails: volume {} vs {cone}", m.volume);
        assert!((m.bbox.max.z - 40.0).abs() < 1e-6, "{n} rails: {:?}", m.bbox);
    }
}

/// Six 3D-sketch spline rails around the circles of `Base` and `Top`, each bulging out to
/// radius 15 halfway up: solid.loft follows all six (the rails' solid of revolution, volume
/// 4500π + 8000 to the splines' fit of the sine), and seventeen are refused.
#[test]
fn six_spline3d_rails_guide_a_solid_loft_and_seventeen_are_refused() {
    let mut s = setup();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rails3d"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let rail_at = |s: &mut Session, a: f64| -> String {
        let pts: Vec<[f64; 3]> = (0..=16)
            .map(|i| {
                let z = f64::from(i) * 2.5;
                let r = 10.0 + 5.0 * (PI * z / 40.0).det_sin();
                [r * a.det_cos(), r * a.det_sin(), z]
            })
            .collect();
        run(s, "sketch.spline3d", json!({ "points": pts }))["curves"][0].as_str().unwrap().to_string()
    };
    let ids: Vec<String> = (0..17).map(|k| rail_at(&mut s, f64::from(k) * 2.0 * PI / 17.0)).collect();
    let six: Vec<String> = (0..6).map(|k| rail_at(&mut s, f64::from(k) * PI / 3.0)).collect();
    run(&mut s, "sketch.finish", json!({}));
    let rails = |ids: &[String]| json!({"rails": ids.iter().map(|c| json!({"sketch": "Rails3d", "curves": [c]})).collect::<Vec<_>>()});
    loft(&mut s, "Six", rails(&six)).unwrap();
    let m = measure(&s, "Six");
    let want = 4500.0 * PI + 8000.0;
    assert!((m.volume - want).abs() < 2e-3 * want, "volume {} vs {want}", m.volume);
    assert!((m.bbox.max.x - 15.0).abs() < 0.05 && (m.bbox.max.z - 40.0).abs() < 1e-6, "{:?}", m.bbox);
    let e = loft(&mut s, "Many", rails(&ids)).unwrap_err();
    assert!(e.contains("1…16"), "{e}");
}

/// A 10 mm square (x 500…510, y 0…10, z = 0) down to a 6 mm one 20 mm below, joined corner to
/// corner by four straight rails: the frustum (h/3 · (A₁ + A₂ + √(A₁A₂))). Built with one rail
/// and edited to all four through timeline.edit; seventeen are refused there too.
#[test]
fn four_corner_rails_make_a_frustum_and_are_an_edit() {
    let mut s = crate::session();
    for (name, z, lo, hi) in [("Big", 0, [500, 0], [510, 10]), ("Small", -20, [502, 2], [508, 8])] {
        run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": lo, "p1": hi}));
        run(&mut s, "sketch.finish", json!({}));
    }
    let made = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Corners"}));
    let corners_id = made["sketch"].as_u64().unwrap_or_else(|| panic!("{made}"));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let corners = [([500.0, 0.0], [502.0, 2.0]), ([510.0, 0.0], [508.0, 2.0]), ([510.0, 10.0], [508.0, 8.0]), ([500.0, 10.0], [502.0, 8.0])];
    let ids: Vec<String> = corners
        .iter()
        .map(|([x0, y0], [x1, y1])| {
            let pts: Vec<[f64; 3]> = (0..=2).map(|i| f64::from(i) / 2.0).map(|f| [x0 + (x1 - x0) * f, y0 + (y1 - y0) * f, -20.0 * f]).collect();
            run(&mut s, "sketch.spline3d", json!({ "points": pts }))["curves"][0].as_str().unwrap().to_string()
        })
        .collect();
    run(&mut s, "sketch.finish", json!({}));
    let rails = |ids: &[String]| json!(ids.iter().map(|c| json!({"sketch": "Corners", "curves": [c]})).collect::<Vec<_>>());
    let p = json!({"sections": [{"sketch": "Big"}, {"sketch": "Small"}], "operation": "new", "body_name": "Frustum", "name": "Railed", "rails": rails(&ids[..1])});
    run(&mut s, "solid.loft", p);
    // timeline.edit takes the rails as they are stored: each sketch by its id.
    let stored = |ids: &[String]| json!(ids.iter().map(|c| json!({"sketch": corners_id, "curves": [c]})).collect::<Vec<_>>());
    run(&mut s, "timeline.edit", json!({"feature": "Railed", "set": {"rails": stored(&ids)}}));
    let want = 20.0 / 3.0 * (100.0 + 36.0 + 60.0);
    let m = measure(&s, "Frustum");
    assert!((m.volume - want).abs() < 1e-3 * want, "volume {} vs {want}", m.volume);
    assert!((m.bbox.min.x - 500.0).abs() < 1e-6 && (m.bbox.max.x - 510.0).abs() < 1e-6 && (m.bbox.min.z + 20.0).abs() < 1e-6, "{:?}", m.bbox);

    // A solid loft an older version left leaning (`rails_leaning`) stays so through a redefine that
    // gives its shape the same inputs, and is on its rails, with a word about it, after one that doesn't.
    let leaning = |s: &Session| matches!(s.doc.find_feature("Railed").unwrap().kind, FeatureKind::Loft { rails_leaning: true, .. });
    run(&mut s, "timeline.edit", json!({"feature": "Railed", "set": {"rails_leaning": true}}));
    for (body, count, stays) in [("Frustum", 4, true), ("Renamed", 4, true), ("Renamed", 3, false)] {
        let params =
            json!({"sections": [{"sketch": "Big"}, {"sketch": "Small"}], "operation": "new", "body_name": body, "rails": rails(&ids[..count])});
        let said = run(&mut s, "timeline.redefine", json!({"feature": "Railed", "command": "solid.loft", "params": params}));
        assert_eq!(leaning(&s), stays, "{body} along {count} rails");
        assert_eq!(said["note"].as_str().is_some_and(|n| n.contains("guide rails")), !stays, "{said}");
    }
    let seventeen: Vec<String> = ids.iter().cycle().take(17).cloned().collect();
    assert!(s.execute("timeline.edit", &json!({"feature": "Railed", "set": {"rails": stored(&seventeen)}})).is_err());
}

/// Whether the loft named `Loft` is marked as leaning off its rails, as an older version made it.
fn leans(s: &Session) -> bool {
    matches!(s.doc.find_feature("Loft").unwrap().kind, FeatureKind::Loft { rails_leaning: true, .. })
}

/// The loft `Loft` (body `Hull`) through closed outlines on the four corners (w, -h), (w, h),
/// (-w, h) and (-w, -h) of each section (name, plane origin, x axis, w, h), drawn as lines or as
/// one closed spline, along three 3D splines through `rails`; marked as a design that an older
/// version saved is on opening. Gives the command's parameters without its name.
fn leaning_hull(s: &mut Session, sections: &[(&str, [f64; 3], [f64; 3], f64, f64)], spline: bool, rails: [Vec<[f64; 3]>; 3]) -> Value {
    for (name, origin, x_dir, w, h) in sections {
        run(s, "sketch.create", json!({"name": name, "plane": {"origin": origin, "x_dir": x_dir, "y_dir": [0, 1, 0]}}));
        if spline {
            run(s, "sketch.spline.fit_point", json!({"points": [[w, -h], [w, h], [-w, h], [-w, -h]], "periodic": true}));
        } else {
            run(s, "sketch.line", json!({"points": [[w, -h], [w, h], [-w, h], [-w, -h], [w, -h]]}));
        }
        run(s, "sketch.finish", json!({}));
    }
    run(s, "sketch.create", json!({"plane": "XY", "name": "Rails"}));
    run(s, "sketch.options", json!({"sketch_3d": true}));
    let rails: Vec<Value> =
        rails.iter().map(|points| json!({"sketch": "Rails", "curves": run(s, "sketch.spline3d", json!({ "points": points }))["curves"]})).collect();
    run(s, "sketch.finish", json!({}));
    let whole: Vec<Value> = sections.iter().map(|(name, ..)| json!({ "sketch": name })).collect();
    let params = json!({"sections": whole, "rails": rails, "operation": "new", "body_name": "Hull"});
    let mut named = params.clone();
    named["name"] = json!("Loft");
    run(s, "solid.loft", named);
    run(s, "timeline.edit", json!({"feature": "Loft", "set": {"rails_leaning": true}}));
    assert!(leans(s));
    params
}

/// The three straight rails up the corners (w, -h), (w, h) and (-w, h) of a taper from w = h = 10
/// at z = 0 to 6 at z = 20.
fn taper_rails() -> [Vec<[f64; 3]>; 3] {
    [[1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]].map(|[x, y]| [(10.0, 0.0), (8.0, 10.0), (6.0, 20.0)].map(|(w, z)| [w * x, w * y, z]).to_vec())
}

const TAPER: [(&str, [f64; 3], [f64; 3], f64, f64); 2] =
    [("Big", [0.0, 0.0, 0.0], [1.0, 0.0, 0.0], 10.0, 10.0), ("Small", [0.0, 0.0, 20.0], [1.0, 0.0, 0.0], 6.0, 6.0)];

/// #38405: a loft an older version left leaning off its rails was made anew by a redefine that sent
/// its whole-sketch sections back as the sketches' profile, by index or by its curves. Those are
/// the same outlines, so it keeps its shape and says nothing. The hull of the report, its bottom
/// tilted, is 29128.5307 mm3 as 0.69.0 made it and 29081.1178 on its rails (measured, reported
/// there: walls bent along rails have no closed form).
#[test]
fn a_leaning_loft_keeps_its_shape_when_its_sections_are_picked_another_way() {
    let mut s = crate::session();
    let sections = [
        ("Bottom", [0.0, 0.0, 0.0], [0.8, 0.0, 0.6], 20.0, 10.0),
        ("Middle", [0.0, 0.0, 40.0], [1.0, 0.0, 0.0], 12.0, 8.0),
        ("Top", [0.0, 0.0, 70.0], [1.0, 0.0, 0.0], 8.0, 6.0),
    ];
    let rail = |x: f64, y: f64| vec![[16.0 * x, 10.0 * y, 12.0 * x], [12.0 * x, 8.0 * y, 40.0], [8.0 * x, 6.0 * y, 70.0]];
    let mut params = leaning_hull(&mut s, &sections, false, [rail(1.0, -1.0), rail(1.0, 1.0), rail(-1.0, 1.0)]);
    let saved = 29128.5307;
    assert!((measure(&s, "Hull").volume - saved).abs() < 1e-6 * saved, "{}", measure(&s, "Hull").volume);
    params["sections"] = json!(["Bottom", "Middle", "Top"].map(|name| json!({"sketch": name, "profiles": [0]})));
    let said = run(&mut s, "timeline.redefine", json!({"feature": "Loft", "command": "solid.loft", "params": params}));
    assert!(leans(&s) && said.get("note").is_none(), "{said}");
    assert!((measure(&s, "Hull").volume - saved).abs() < 1e-6 * saved, "{}", measure(&s, "Hull").volume);

    // One closed spline a section, picked by its index and by its curve.
    let mut s = crate::session();
    let mut params = leaning_hull(&mut s, &TAPER, true, taper_rails());
    let saved = measure(&s, "Hull").volume;
    for pick in [json!([0]), json!([["s1"]])] {
        params["sections"] = json!(["Big", "Small"].map(|name| json!({"sketch": name, "profiles": pick})));
        let said = run(&mut s, "timeline.redefine", json!({"feature": "Loft", "command": "solid.loft", "params": params}));
        assert!(leans(&s) && said.get("note").is_none(), "{pick}: {said}");
        assert!((measure(&s, "Hull").volume - saved).abs() < 1e-9 * saved, "{pick}: {} was {saved}", measure(&s, "Hull").volume);
    }
}

/// Sections that do change drop the mark, and the redefine says so: here the two squares the other
/// way round, still the frustum 20/3 (20^2 + 12^2 + 20 * 12) = 15680/3.
#[test]
fn a_leaning_loft_with_other_sections_is_made_on_its_rails() {
    let mut s = crate::session();
    let mut params = leaning_hull(&mut s, &TAPER, false, taper_rails());
    params["sections"] = json!([{"sketch": "Small", "profiles": [0]}, {"sketch": "Big", "profiles": [0]}]);
    let said = run(&mut s, "timeline.redefine", json!({"feature": "Loft", "command": "solid.loft", "params": params}));
    assert!(!leans(&s), "its sections changed places");
    assert!(said["note"].as_str().is_some_and(|n| n.contains("guide rails")), "{said}");
    let (volume, want) = (measure(&s, "Hull").volume, 15680.0 / 3.0);
    assert!((volume - want).abs() < 1e-3 * want, "volume {volume} vs {want}");
}

/// What counts as the same sections, for a solid and a surface loft: a square a line cuts in two is
/// the whole sketch or both its profiles, and neither half alone, nor is one half the other. One
/// section fewer, or the sections in another order, are other sections.
#[test]
fn loft_sections_are_compared_by_their_outlines() {
    use solidcraft_doc::ProfileSel;
    let mut s = crate::session();
    for (name, z, w) in [("Cut", 0, 10), ("Top", 20, 6)] {
        run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        run(&mut s, "sketch.line", json!({"points": [[w, -w], [w, w], [-w, w], [-w, -w], [w, -w]]}));
        if name == "Cut" {
            run(&mut s, "sketch.line", json!({"points": [[4, -10], [4, 10]]}));
        }
        run(&mut s, "sketch.finish", json!({}));
    }
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Cut"}, {"sketch": "Top"}], "operation": "new", "body_name": "Solid", "name": "Solid"}));
    run(&mut s, "surface.loft", json!({"sections": [{"sketch": "Cut"}, {"sketch": "Top"}], "body_name": "Sheet", "name": "Sheet"}));
    let st = s.model.state();
    for name in ["Solid", "Sheet"] {
        let f = s.doc.find_feature(name).unwrap();
        // The loft with profiles `pick` of the cut square for its first section.
        let with = |pick: &[usize]| {
            let mut kind = f.kind.clone();
            let picked = ProfileSel::Indices { indices: pick.to_vec() };
            match &mut kind {
                FeatureKind::Loft { sections, .. } => sections[0].profiles = picked,
                FeatureKind::SurfaceLoft { sections, .. } => sections[0].profiles = Some(picked),
                _ => panic!("{name} is a loft"),
            }
            kind
        };
        let same = |a: &FeatureKind, b: &FeatureKind| solidcraft_doc::same_loft_sections(&s.doc, &st, f.component, a, b);
        assert!(same(&f.kind, &with(&[0, 1])), "{name}: both profiles are the whole sketch");
        assert!(!same(&f.kind, &with(&[0])) && !same(&f.kind, &with(&[1])), "{name}: one profile fewer");
        assert!(!same(&with(&[0]), &with(&[1])), "{name}: another profile");
        let (mut turned, mut fewer) = (f.kind.clone(), f.kind.clone());
        for (kind, turn) in [(&mut turned, true), (&mut fewer, false)] {
            match kind {
                FeatureKind::Loft { sections, .. } if turn => sections.reverse(),
                FeatureKind::SurfaceLoft { sections, .. } if turn => sections.reverse(),
                FeatureKind::Loft { sections, .. } => sections.truncate(1),
                FeatureKind::SurfaceLoft { sections, .. } => sections.truncate(1),
                _ => panic!("{name} is a loft"),
            }
        }
        assert!(!same(&f.kind, &turned) && !same(&f.kind, &fewer), "{name}: another order, one section fewer");
    }
}

/// An older surface loft that builds a construction curve (`omit_construction` false) keeps its
/// shape when its sections are picked again, in another order and without a word about that choice.
/// Told to leave the curve out, it is another loft, also with the very same picks. The sections are
/// three sides of the taper's squares, the third a construction line, so each wall is a trapezoid
/// of (20 + 12) / 2 * sqrt(20^2 + 4^2) mm2.
#[test]
fn a_leaning_surface_loft_keeps_its_construction_curves_when_picked_again() {
    let mut s = crate::session();
    for (name, origin, _, w, h) in TAPER {
        run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": origin, "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        for (id, from, to) in [("r", [w, -h], [w, h]), ("t", [w, h], [-w, h]), ("l", [-w, h], [-w, -h])] {
            run(&mut s, "sketch.line", json!({"points": [from, to], "ids": [id]}));
        }
        run(&mut s, "sketch.construction", json!({"curves": ["l"], "value": true}));
        run(&mut s, "sketch.finish", json!({}));
    }
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rails"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let rails: Vec<Value> = taper_rails()
        .iter()
        .map(|points| json!({"sketch": "Rails", "curves": run(&mut s, "sketch.spline3d", json!({ "points": points }))["curves"]}))
        .collect();
    run(&mut s, "sketch.finish", json!({}));
    let picked = |curves: Value| json!(["Big", "Small"].map(|name| json!({"sketch": name, "curves": curves})));
    let mut params = json!({"sections": picked(json!(["r", "t", "l"])), "rails": rails, "body_name": "Hull"});
    let mut first = params.clone();
    first["name"] = json!("Loft");
    first["omit_construction"] = json!(false);
    run(&mut s, "surface.loft", first);
    run(&mut s, "timeline.edit", json!({"feature": "Loft", "set": {"rails_leaning": true}}));
    let leans = |s: &Session| matches!(s.doc.find_feature("Loft").unwrap().kind, FeatureKind::SurfaceLoft { rails_leaning: true, .. });
    let wall = 16.0 * 416.0_f64.sqrt();
    let walls = |s: &Session| measure(s, "Hull").area / wall;
    assert!(leans(&s) && (walls(&s) - 3.0).abs() < 1e-3, "{}", walls(&s));

    params["sections"] = picked(json!(["t", "l", "r"]));
    let said = run(&mut s, "timeline.redefine", json!({"feature": "Loft", "command": "surface.loft", "params": params}));
    assert!(leans(&s) && said.get("note").is_none(), "{said}");
    assert!((walls(&s) - 3.0).abs() < 1e-3, "{}", walls(&s));

    params["omit_construction"] = json!(true);
    let said = run(&mut s, "timeline.redefine", json!({"feature": "Loft", "command": "surface.loft", "params": params}));
    assert!(!leans(&s), "its outline lost a side");
    assert!(said["note"].as_str().is_some_and(|n| n.contains("guide rails")), "{said}");
    assert!((walls(&s) - 2.0).abs() < 1e-3, "{}", walls(&s));
}

/// Two versions of a surface loft are compared each with its own `omit_construction`, for a
/// section in a plane and for one through a 3D curve: a construction line counts only in the
/// version that builds it.
#[test]
fn surface_loft_sections_are_compared_with_their_own_construction_choice() {
    let mut s = crate::session();
    // the line or curve each section is drawn with, before its construction line `c`
    let mut drawn = Vec::new();
    for (name, z) in [("Flat", 0), ("Space", 10)] {
        run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        let made = if name == "Flat" {
            run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]]}))
        } else {
            run(&mut s, "sketch.options", json!({"sketch_3d": true}));
            run(&mut s, "sketch.spline3d", json!({"points": [[0, 0, 10], [5, 0, 13], [10, 0, 10]]}))
        };
        drawn.push(made["curves"][0].as_str().unwrap().to_owned());
        run(&mut s, "sketch.line", json!({"points": [[10, 0], [16, 0]], "ids": ["c"]}));
        run(&mut s, "sketch.construction", json!({"curves": ["c"], "value": true}));
        run(&mut s, "sketch.finish", json!({}));
    }
    let both = json!([{"sketch": "Flat", "curves": [drawn[0], "c"]}, {"sketch": "Space", "curves": [drawn[1], "c"]}]);
    run(&mut s, "surface.loft", json!({"sections": both, "omit_construction": false, "body_name": "Sheet", "name": "Sheet"}));
    let st = s.model.state();
    let f = s.doc.find_feature("Sheet").unwrap();
    // The loft with section `i` picked as `curves`, and with that choice.
    let with = |i: usize, curves: &[&str], omit: bool| {
        let mut kind = f.kind.clone();
        let FeatureKind::SurfaceLoft { sections, omit_construction, .. } = &mut kind else { panic!("Sheet is a surface loft") };
        sections[i].curves = curves.iter().map(|&c| c.to_owned()).collect();
        // the other section holds no construction line, so only section `i` can differ
        sections[1 - i].curves = vec![drawn[1 - i].clone()];
        *omit_construction = omit;
        kind
    };
    let same = |a: &FeatureKind, b: &FeatureKind| solidcraft_doc::same_loft_sections(&s.doc, &st, f.component, a, b);
    for (i, a) in drawn.iter().map(String::as_str).enumerate() {
        let (built, left_out) = (with(i, &[a, "c"], false), with(i, &[a, "c"], true));
        // (a 3D path picked from its other end runs the other way, so only the flat one is compared)
        if i == 0 {
            assert!(same(&built, &with(i, &["c", a], false)), "the same curves in another order");
        }
        assert!(!same(&built, &left_out) && !same(&left_out, &built), "section {i}: the same words, one curve fewer");
        assert!(!same(&built, &with(i, &[a], false)), "section {i}: the construction line is not picked");
        assert!(same(&left_out, &with(i, &[a], true)), "section {i}: left out or not picked");
        assert!(same(&left_out, &with(i, &[a], false)), "section {i}: nothing left to leave out");
    }
}

/// #12188: a fuselage lofted through three ellipses along four guide rails (a tester's script on
/// the pull request) is shelled with no face removed, as the same loft without rails is: the
/// rails' warp kept the sections tangent where their arcs meet, so the loft has no crease for
/// the offset to open.
#[test]
fn a_fuselage_lofted_along_four_rails_can_be_shelled() {
    let mut s = crate::session();
    let script: Vec<Value> = serde_json::from_str(FUSELAGE).unwrap();
    for c in &script {
        run(&mut s, c["command"].as_str().unwrap(), c["params"].clone());
    }
    let solid = measure(&s, "Fuselage").volume;
    run(&mut s, "solid.shell", json!({"faces": [], "thickness": 0.8, "body": "Fuselage", "name": "Hollow"}));
    let hollow = measure(&s, "Fuselage").volume;
    assert!(hollow > 0.0 && hollow < 0.1 * solid, "{hollow} of {solid}");
}

/// Lofts through circles and ellipses along three and four rails, saved by the 0.69.0 release:
/// they rebuild to its volumes, with nothing kept as a fixed saved body, so an edit reaches them.
/// Their sections are spaced as 0.69.0 spaced them, by homogeneous control points; the spacing
/// since #33625 moves these volumes by 7e-5 and 3e-5 of themselves. The volumes are 0.69.0's own
/// measures: the walls between the sections have no closed form.
#[test]
fn curved_lofts_along_rails_saved_by_0_69_0_rebuild_as_they_were() {
    for (file, saved) in [("loft-circles-three-rails", 337166.153861), ("loft-ellipses-four-rails", 446908.254513)] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("src/tests/fixtures/{file}-0.69.0.sc"));
        let mut s = crate::session();
        run(&mut s, "doc.open", json!({"path": path}));
        let said = s.settle_recheck(true).join(" ");
        assert!(!said.contains("differently"), "{file}: {said}");
        let mut again = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        for s in [&mut s, &mut again] {
            let volume = measure(s, "L").volume;
            assert!((volume - saved).abs() < 1e-9 * saved, "{file}: {volume}, 0.69.0 made {saved}");
        }
    }
}

/// The fuselage with its ellipses drawn as four conics each, every one ending `gap` mm past the
/// point the next starts at (short of it, for a gap below zero): the loft is the one through the
/// conics that meet exactly. Where a section closes, a gap past the start was read as a step back
/// of the wall's control net, and the loft was refused as doubling back on itself.
#[test]
fn a_loft_through_sections_that_close_within_a_rounding_error_builds() {
    let script: Vec<Value> = serde_json::from_str(FUSELAGE).unwrap();
    let volume = |gap: f64| {
        let mut s = crate::session();
        for c in &script {
            let p = &c["params"];
            if c["command"] != "sketch.ellipse" {
                run(&mut s, c["command"].as_str().unwrap(), p.clone());
                continue;
            }
            let (y, z) = (p["center"][0].as_f64().unwrap(), p["center"][1].as_f64().unwrap());
            let (a, b) = (p["major"][0].as_f64().unwrap() - y, p["minor_radius"].as_f64().unwrap());
            let starts = [[y + a, z], [y, z + b], [y - a, z], [y, z - b]];
            let ends = [[y - gap, z + b], [y - a, z - gap], [y + gap, z - b], [y + a, z + gap]];
            let apexes = [[y + a, z + b], [y - a, z + b], [y - a, z - b], [y + a, z - b]];
            for ((start, end), apex) in starts.iter().zip(ends).zip(apexes) {
                // rho = √2 − 1 is a quarter of an ellipse (weight √½).
                run(&mut s, "sketch.conic", json!({"start": start, "end": end, "apex": apex, "rho": std::f64::consts::SQRT_2 - 1.0}));
            }
        }
        measure(&s, "Fuselage").volume
    };
    let met = volume(0.0);
    for gap in [1e-11, 1e-9, -1e-9] {
        let v = volume(gap);
        assert!((v - met).abs() < 1e-9 * met, "gap {gap}: {v} vs {met}");
    }
}

/// The fuselage: ellipses at x = 30, 150 and 380 and fit-point rails along its top, bottom and
/// both sides.
const FUSELAGE: &str = r#"[{"command":"sketch.create","params":{"name":"S0","plane":{"origin":[30,0,0],"x_dir":[0,1,0],"y_dir":[0,0,1]}}},{"command":"sketch.ellipse","params":{"center":[0,0.0],"major":[22,0.0],"minor_radius":20.0}},{"command":"sketch.finish","params":{}},{"command":"sketch.create","params":{"name":"S1","plane":{"origin":[150,0,0],"x_dir":[0,1,0],"y_dir":[0,0,1]}}},{"command":"sketch.ellipse","params":{"center":[0,5.0],"major":[40,5.0],"minor_radius":40.0}},{"command":"sketch.finish","params":{}},{"command":"sketch.create","params":{"name":"S2","plane":{"origin":[380,0,0],"x_dir":[0,1,0],"y_dir":[0,0,1]}}},{"command":"sketch.ellipse","params":{"center":[0,5.0],"major":[10,5.0],"minor_radius":10.0}},{"command":"sketch.finish","params":{}},{"command":"sketch.create","params":{"name":"RT","plane":{"origin":[0,0,0],"x_dir":[1,0,0],"y_dir":[0,0,1]}}},{"command":"sketch.spline.fit_point","params":{"points":[[30,20],[80,42],[150,45],[260,35],[380,15]],"ids":["r"]}},{"command":"sketch.finish","params":{}},{"command":"sketch.create","params":{"name":"RB","plane":{"origin":[0,0,0],"x_dir":[1,0,0],"y_dir":[0,0,1]}}},{"command":"sketch.spline.fit_point","params":{"points":[[30,-20],[90,-38],[150,-35],[270,-15],[380,-5]],"ids":["r"]}},{"command":"sketch.finish","params":{}},{"command":"sketch.create","params":{"name":"RS","plane":{"origin":[0,0,0],"x_dir":[1,0,0],"y_dir":[0,1,0]}}},{"command":"sketch.spline.fit_point","params":{"points":[[30,22.0],[90,40],[150,39.68626966596886],[260,26],[380,8.660254037844386]],"ids":["r"]}},{"command":"sketch.finish","params":{}},{"command":"sketch.create","params":{"name":"RS2","plane":{"origin":[0,0,0],"x_dir":[1,0,0],"y_dir":[0,1,0]}}},{"command":"sketch.spline.fit_point","params":{"points":[[30,-22.0],[90,-40],[150,-39.68626966596886],[260,-26],[380,-8.660254037844386]],"ids":["r"]}},{"command":"sketch.finish","params":{}},{"command":"solid.loft","params":{"sections":[{"sketch":"S0"},{"sketch":"S1"},{"sketch":"S2"}],"body_name":"Fuselage","rails":[{"sketch":"RT","curves":["s1"]},{"sketch":"RB","curves":["s1"]},{"sketch":"RS","curves":["s1"]},{"sketch":"RS2","curves":["s1"]}]}}]"#;

/// To [`setup`]'s sketches, [`setup`]'s arc rail drawn as two pieces in two sketches (#15267):
/// `LowerRail` on XZ the arc's lower half `lower`, from (10, 0, 0) to its widest point
/// (15, 0, 20), and `UpperRail` on XZ the upper half `upper` on to (10, 0, 40) (each through its
/// point of the arc at z = 10 or 30, x = C + √(R² − 10²)); and `Away` on XZ the line `apart` at
/// x = 20, which meets neither.
fn split_rail(s: &mut Session) {
    let x = C + (R * R - 100.0).sqrt();
    for (name, id, start, end, through) in
        [("LowerRail", "lower", [10.0, 0.0], [15.0, -20.0], [x, -10.0]), ("UpperRail", "upper", [15.0, -20.0], [10.0, -40.0], [x, -30.0])]
    {
        run(s, "sketch.create", json!({"plane": "XZ", "name": name}));
        run(s, "sketch.arc.three_point", json!({"start": start, "end": end, "through": through, "id": id}));
        run(s, "sketch.finish", json!({}));
    }
    run(s, "sketch.create", json!({"plane": "XZ", "name": "Away"}));
    run(s, "sketch.line", json!({"points": [[20, -20], [20, -40]], "ids": ["apart"]}));
    run(s, "sketch.finish", json!({}));
}

/// One rail made of the arc's two halves from two sketches (#15267) shapes the loft as the
/// whole arc drawn in one sketch does: the arc's solid of revolution, π∫r² dz, named the same.
/// The piece of the rail's own sketch saves as its id and the other as `{sketch, curve}`; the
/// loft reopens the same, and the pieces may be listed either way round.
#[test]
fn a_rail_of_curves_from_two_sketches_shapes_a_loft_as_one_sketchs_rail_does() {
    let mut s = setup();
    split_rail(&mut s);
    loft(&mut s, "Whole", json!({"rails": [{"sketch": "Rail", "curves": ["arc"]}]})).unwrap();
    let rail = json!([{"sketch": "LowerRail", "curves": ["lower", {"sketch": "UpperRail", "curve": "upper"}]}]);
    loft(&mut s, "Split", json!({"rails": rail, "name": "Chained"})).unwrap();
    let volume = PI * (40.0 * C * C + 2.0 * C * root_integral() + 40.0 * R * R - 2.0 * 8000.0 / 3.0);
    let m = measure(&s, "Split");
    assert!((m.volume - volume).abs() < 2e-3 * volume, "volume {} vs {volume}", m.volume);
    assert!((m.volume - measure(&s, "Whole").volume).abs() < 1e-3 * volume, "split {} vs whole", m.volume);
    assert!((m.bbox.max.x - 15.0).abs() < 1e-2, "{:?}", m.bbox);
    assert_eq!(face_names(&mut s, "Whole"), face_names(&mut s, "Split"));

    let saved = s.doc.to_json();
    let upper = s.doc.features.iter().find(|f| f.name == "UpperRail").unwrap().id;
    let v: Value = serde_json::from_str(&saved).unwrap();
    let chained = v["features"].as_array().unwrap().iter().find(|f| f["name"] == "Chained").unwrap();
    assert_eq!(chained["rails"][0]["curves"], json!(["lower", {"sketch": upper, "curve": "upper"}]), "{chained}");
    let reopened = crate::session_new(solidcraft_doc::Document::from_json(&saved).unwrap());
    assert!((measure(&reopened, "Split").volume - m.volume).abs() < 1e-9 * volume);

    let backwards = json!([{"sketch": "UpperRail", "curves": ["upper", {"sketch": "LowerRail", "curve": "lower"}]}]);
    loft(&mut s, "Backwards", json!({"rails": backwards})).unwrap();
    assert!((measure(&s, "Backwards").volume - m.volume).abs() < 1e-6 * volume);
}

/// A surface loft follows the same two-sketch rail (#15267) as the whole arc: area 2∫r dz.
#[test]
fn a_surface_loft_follows_a_rail_of_curves_from_two_sketches() {
    let mut s = setup();
    split_rail(&mut s);
    let rail = json!([{"sketch": "UpperRail", "curves": [{"sketch": "LowerRail", "curve": "lower"}, "upper"]}]);
    run(
        &mut s,
        "surface.loft",
        json!({"sections": [{"sketch": "Low", "curves": ["l"]}, {"sketch": "High", "curves": ["l"]}], "rails": rail, "body_name": "Sail"}),
    );
    let m = measure(&s, "Sail");
    let area = 2.0 * (40.0 * C + root_integral());
    assert!((m.area - area).abs() < 2e-3 * area, "area {} vs {area}", m.area);
}

/// A box edge and two sketch sections form a 10 × 30 mm sheet along a straight guide.
#[test]
fn a_surface_loft_follows_a_rail_with_a_body_edge_section() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Box"}));
    for (name, z) in [("Middle", 25), ("High", 40)] {
        run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "ids": ["section"]}));
        run(&mut s, "sketch.finish", json!({}));
    }
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Guide"}));
    run(&mut s, "sketch.line", json!({"points": [[10, -10], [10, -40]], "ids": ["rail"]}));
    run(&mut s, "sketch.finish", json!({}));
    let mut params = json!({
        "sections": [{"body": "Box", "edges": [[5, 0, 10]]}, {"sketch": "Middle", "curves": ["section"]}, {"sketch": "High", "curves": ["section"]}],
        "rails": [{"sketch": "Guide", "curves": ["rail"]}],
        "body_name": "Sheet"
    });
    run(&mut s, "surface.loft", params.clone());
    let area = measure(&s, "Sheet").area;
    assert!((area - 300.0).abs() < 1e-4, "{area}");
    // kept from the box's edge, z = 10, to the middle section, z = 25
    params["keep_between"] = json!([0, 1]);
    params["body_name"] = json!("Lower");
    run(&mut s, "surface.loft", params.clone());
    let area = measure(&s, "Lower").area;
    assert!((area - 150.0).abs() < 1e-4, "{area}");
    params["keep_between"] = Value::Null;
    params["continuity"] = json!(["g1", "g0"]);
    params["body_name"] = json!("TangentSheet");
    let error = s.execute("surface.loft", &params).unwrap_err();
    assert!(error.to_string().contains("G1 and G2 need an open edge of a surface"), "{error}");
}

/// A guided continuation between coplanar supports keeps its 10 × 30 mm extension at G1
/// and G2. The guide runs within the plane, so it meets both continuity conditions.
#[test]
fn a_surface_loft_follows_a_rail_with_g1_or_g2_at_a_sheet_edge() {
    let mut s = Session::default();
    for (name, z) in [("Base", 0), ("Middle", 25), ("High", 40)] {
        run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "ids": ["section"]}));
        run(&mut s, "sketch.finish", json!({}));
    }
    run(&mut s, "surface.extrude", json!({"sketch": "Base", "curves": ["section"], "distance": 10, "body_name": "Support"}));
    run(&mut s, "surface.extrude", json!({"sketch": "High", "curves": ["section"], "distance": 10, "body_name": "FarSupport"}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Guide"}));
    run(&mut s, "sketch.line", json!({"points": [[10, -10], [10, -40]], "ids": ["rail"]}));
    run(&mut s, "sketch.finish", json!({}));
    for (order, name) in [("g1", "TangentSheet"), ("g2", "CurvatureSheet")] {
        let mut params = json!({
            "sections": [{"body": "Support", "edges": [[5, 0, 10]]}, {"sketch": "Middle", "curves": ["section"]}, {"body": "FarSupport", "edges": [[5, 0, 40]]}],
            "rails": [{"sketch": "Guide", "curves": ["rail"]}],
            "continuity": [order, order],
            "crown": [-0.5, 0.0],
            "body_name": name
        });
        run(&mut s, "surface.loft", params.clone());
        let area = measure(&s, name).area;
        assert!((area - 300.0).abs() < 1e-4, "{order}: {area}");
        // it is fitted through its sections, so none of them is a line of its face to stop at
        params["keep_between"] = json!([0, 1]);
        let error = s.execute("surface.loft", &params).unwrap_err().to_string();
        assert!(error.contains("cannot stop at an inner section"), "{order}: {error}");
    }
}

/// A straight guide leans out of the support plane. Adaptation keeps its ends and makes
/// its first two derivatives agree with the plane, while leaving its sketch in the design.
#[test]
fn guided_g2_loft_can_adapt_a_copy_of_its_guide() {
    let mut s = Session::default();
    for (name, origin) in [("Base", [0, 0, 0]), ("High", [0, 3, 40])] {
        run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": origin, "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "ids": ["section"]}));
        run(&mut s, "sketch.finish", json!({}));
    }
    run(&mut s, "surface.extrude", json!({"sketch": "Base", "curves": ["section"], "distance": 10, "body_name": "Support"}));
    run(&mut s, "sketch.create", json!({"name": "Guide", "plane": {"origin": [10, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}}));
    run(&mut s, "sketch.line", json!({"points": [[0, 10], [3, 40]], "ids": ["rail"]}));
    run(&mut s, "sketch.finish", json!({}));
    let guide_before = s.doc.find_feature("Guide").unwrap().kind.clone();
    let mut params = json!({
        "sections": [{"body": "Support", "edges": [[5, 0, 10]]}, {"sketch": "High", "curves": ["section"]}],
        "rails": [{"sketch": "Guide", "curves": ["rail"]}],
        "continuity": ["g2", "g0"],
        "crown": [-0.5, 0.0],
        "body_name": "Sheet"
    });
    let error = s.execute("surface.loft", &params).unwrap_err();
    assert!(error.to_string().contains("must leave the face tangent"), "{error}");
    params["adapt_guide"] = json!(true);
    run(&mut s, "surface.loft", params);
    assert_eq!(s.doc.find_feature("Guide").unwrap().kind, guide_before);
    assert!(measure(&s, "Sheet").area >= 10.0 * 30.0);
}

/// A rail's pieces from other sketches are refused when they do not join the rest end to end,
/// name no sketch or curve, or a sketch that is not there; the design is left as it was.
#[test]
fn a_rail_of_pieces_that_do_not_meet_is_refused() {
    let mut s = setup();
    split_rail(&mut s);
    let before = s.doc.features.len();
    for curves in [
        json!(["lower", {"sketch": "Away", "curve": "apart"}]),
        json!(["lower", {"sketch": "UpperRail"}]),
        json!(["lower", {"curve": "upper"}]),
        json!(["lower", {"sketch": "Nowhere", "curve": "upper"}]),
        json!(["lower", {"sketch": "UpperRail", "curve": "nope"}]),
        json!(["lower", 7]),
    ] {
        let rails = json!([{"sketch": "LowerRail", "curves": curves}]);
        assert!(loft(&mut s, "Bad", json!({"rails": rails})).is_err(), "{curves}");
    }
    assert_eq!(s.doc.features.len(), before);
}

/// To [`setup`]'s sketches, two plates whose edges at y = 0 are the arc rail's halves (#15267):
/// `Lower` from z = 0 to 20 and `Upper` from there to 40, both on to x = 25 and 6 thick.
fn plates(s: &mut Session) {
    let x = C + (R * R - 100.0).sqrt();
    for (name, from, to, through) in [("Lower", [10.0, 0.0], [15.0, 20.0], [x, 10.0]), ("Upper", [15.0, 20.0], [10.0, 40.0], [x, 30.0])] {
        let plane = json!({"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]});
        run(s, "sketch.create", json!({"plane": plane, "name": format!("{name} outline")}));
        run(s, "sketch.arc.three_point", json!({"start": from, "end": to, "through": through, "id": "arc"}));
        run(s, "sketch.line", json!({"points": [to, [25.0, to[1]], [25.0, from[1]], from]}));
        run(s, "sketch.finish", json!({}));
        run(s, "solid.extrude", json!({"sketch": format!("{name} outline"), "distance": 6, "operation": "new", "body_name": name}));
    }
}

/// A point on the edge of [`plates`]' `Lower` (z = 10) and on `Upper`'s (z = 30).
fn on_edge(z: f64) -> [f64; 3] {
    [C + (R * R - 100.0).sqrt(), 0.0, z]
}

/// A body's edges are pieces of a rail as sketch curves are (#15267): the arc on two bodies' edges,
/// or half on an edge and half in a sketch, shapes the loft as the arc drawn in one sketch does. The
/// edges are linked curves of one 3D sketch, so the loft follows the body, and one Undo takes both.
#[test]
fn a_rail_of_a_bodys_edges_shapes_a_loft_as_a_sketchs_rail_does_and_follows_the_body() {
    let mut s = setup();
    split_rail(&mut s);
    plates(&mut s);
    let volume = PI * (40.0 * C * C + 2.0 * C * root_integral() + 40.0 * R * R - 2.0 * 8000.0 / 3.0);
    let before = s.doc.features.len();
    let lower = json!({"edge": on_edge(10.0), "body": "Lower"});
    let upper = json!({"edge": on_edge(30.0)});
    loft(&mut s, "Edges", json!({"rails": [{"curves": [lower, upper]}]})).unwrap();
    assert_eq!(s.doc.features.len(), before + 2, "one sketch holds both edges");
    let m = measure(&s, "Edges");
    assert!((m.volume - volume).abs() < 2e-3 * volume, "volume {} vs {volume}", m.volume);
    assert!((m.bbox.max.x - 15.0).abs() < 1e-2, "{:?}", m.bbox);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.features.len(), before, "one Undo takes the loft and its sketch");

    for (name, rail) in [
        ("Mixed", json!({"sketch": "LowerRail", "curves": ["lower", {"edge": on_edge(30.0), "body": "Upper"}]})),
        ("Between", json!({"curves": [{"edge": on_edge(10.0)}, {"sketch": "UpperRail", "curve": "upper"}]})),
    ] {
        loft(&mut s, name, json!({"rails": [rail]})).unwrap();
        let m = measure(&s, name);
        assert!((m.volume - volume).abs() < 2e-3 * volume, "{name}: volume {} vs {volume}", m.volume);
    }

    // A plate whose edge is a spline: once a control point moves, the loft is the new edge's.
    let revolved = |out: f64| {
        let (xs, zs) = ([10.0, out, 18.0, 10.0], [0.0, 12.0, 28.0, 40.0]);
        let at = |c: [f64; 4], t: f64| {
            let u = 1.0 - t;
            c[0] * u * u * u + 3.0 * c[1] * u * u * t + 3.0 * c[2] * u * t * t + c[3] * t * t * t
        };
        let n = 2000;
        let slab = |k: usize| {
            let (a, b) = (k as f64 / n as f64, (k + 1) as f64 / n as f64);
            PI * at(xs, 0.5 * (a + b)).det_powi(2) * (at(zs, b) - at(zs, a))
        };
        (0..n).map(slab).sum::<f64>()
    };
    let plane = json!({"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]});
    run(&mut s, "sketch.create", json!({"plane": plane, "name": "Wave"}));
    let spline = run(&mut s, "sketch.spline.control_point", json!({"points": [[10, 0], [18, 12], [18, 28], [10, 40]]}));
    run(&mut s, "sketch.line", json!({"points": [[10, 40], [30, 40], [30, 0], [10, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Wave", "distance": 6, "operation": "new", "body_name": "Waved"}));
    loft(&mut s, "Follows", json!({"rails": [{"curves": [{"edge": [16, 0, 20], "body": "Waved"}]}]})).unwrap();
    let drawn = measure(&s, "Follows").volume;
    assert!((drawn - revolved(18.0)).abs() < 2e-3 * drawn, "{drawn} vs {}", revolved(18.0));
    run(&mut s, "sketch.edit", json!({"sketch": "Wave"}));
    let second = {
        let id = s.doc.find_feature("Wave").unwrap().id;
        let points = s.model.state().sketch(id).unwrap().sketch.points.clone();
        points.iter().find(|q| (q.pos.x - 18.0).abs() < 1e-9 && (q.pos.y - 12.0).abs() < 1e-9).unwrap_or_else(|| panic!("{spline}")).id.clone()
    };
    run(&mut s, "sketch.move_point", json!({"point": second, "to": [24, 12]}));
    run(&mut s, "sketch.finish", json!({}));
    let moved = measure(&s, "Follows").volume;
    assert!((moved - revolved(24.0)).abs() < 2e-3 * moved, "{moved} vs {}", revolved(24.0));
    let reopened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!((measure(&reopened, "Follows").volume - moved).abs() < 1e-9 * moved);
}

/// Surface Loft, Sweep and Surface Sweep take edges in their rails too (#15267), and a loft's
/// centerline is an edge as it is a curve.
#[test]
fn every_rail_and_a_centerline_take_a_bodys_edges() {
    let mut s = setup();
    plates(&mut s);
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Axis"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, 40]], "ids": ["axis"]}));
    run(&mut s, "sketch.finish", json!({}));
    let rails = json!([{"curves": [{"edge": on_edge(10.0)}, {"edge": on_edge(30.0)}]}]);
    let area = 2.0 * (40.0 * C + root_integral());
    let volume = PI * (40.0 * C * C + 2.0 * C * root_integral() + 40.0 * R * R - 2.0 * 8000.0 / 3.0);
    let lines = json!([{"sketch": "Low", "curves": ["l"]}, {"sketch": "High", "curves": ["l"]}]);
    run(&mut s, "surface.loft", json!({"sections": lines, "rails": rails, "body_name": "Sail"}));
    let sail = measure(&s, "Sail").area;
    assert!((sail - area).abs() < 2e-3 * area, "area {sail} vs {area}");
    let path = json!({"path_sketch": "Axis", "path": ["axis"], "rails": rails});
    let mut p = json!({"sketch": "Base", "operation": "new", "body_name": "Swept"});
    p.as_object_mut().unwrap().extend(path.as_object().unwrap().clone());
    run(&mut s, "solid.sweep", p);
    let swept = measure(&s, "Swept").volume;
    assert!((swept - volume).abs() < 2e-3 * volume, "volume {swept} vs {volume}");
    let mut p = json!({"sketch": "Low", "curves": ["l"], "body_name": "Swept sail"});
    p.as_object_mut().unwrap().extend(path.as_object().unwrap().clone());
    run(&mut s, "surface.sweep", p);
    let sail = measure(&s, "Swept sail").area;
    assert!((sail - area).abs() < 2e-3 * area, "area {sail} vs {area}");
    // Without a `sketch`, a sweep takes the last one drawn, not the one its rail's edges go into.
    let mut circle = json!({"operation": "new", "body_name": "Unnamed"});
    let mut line = json!({"curves": ["l"], "body_name": "Unnamed sail"});
    for given in [&mut circle, &mut line] {
        given.as_object_mut().unwrap().extend(path.as_object().unwrap().clone());
    }
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Last circle"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.sweep", circle);
    let unnamed = measure(&s, "Unnamed").volume;
    assert!((unnamed - swept).abs() < 1e-6 * swept, "{unnamed} vs {swept}");
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Last line"}));
    run(&mut s, "sketch.line", json!({"points": [[-10, 0], [10, 0]], "ids": ["l"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.sweep", line);
    let unnamed = measure(&s, "Unnamed sail").area;
    assert!((unnamed - sail).abs() < 1e-6 * sail, "{unnamed} vs {sail}");
    // Along the plates' far edges, straight up from (25, 0, 0), the circles stay a cylinder.
    let far = json!({"curves": [{"edge": [25, 0, 10], "body": "Lower"}, {"edge": [25, 0, 30], "body": "Upper"}]});
    loft(&mut s, "Straight", json!({"centerline": far})).unwrap();
    let straight = measure(&s, "Straight").volume;
    assert!((straight - 4000.0 * PI).abs() < 1e-3 * 4000.0 * PI, "{straight}");
}

/// An edge that can't be a rail's piece is refused with what is wrong with it, and nothing is left.
#[test]
fn a_rail_edge_that_cannot_be_followed_is_refused() {
    let mut s = setup();
    plates(&mut s);
    let before = s.doc.features.len();
    for (params, says) in [
        (json!({"rails": [{"curves": [{"edge": [0, 0, 100]}]}]}), "no body has an edge at [0, 0, 100]"),
        (json!({"rails": [{"curves": [{"edge": on_edge(10.0), "body": "Nowhere"}]}]}), "no body `Nowhere`"),
        (json!({"rails": [{"curves": [{"edge": [20, 0, 20]}]}]}), "edges of more than one body"),
        (json!({"rails": [{"curves": [{"edge": [1, 2]}]}]}), "a point [x, y, z] on the edge"),
        (json!({"rails": [{"curves": [{"edge": on_edge(10.0), "at": 1}]}]}), "not `at`"),
        (json!({"rails": [{"curves": ["arc", {"edge": on_edge(10.0)}]}]}), "needs the `sketch`"),
        (json!({"rails": [{"curves": [{"edge": on_edge(10.0)}]}]}), ""),
        (json!({"centerline": {"sketch": "Rail", "curves": ["arc", {"edge": on_edge(10.0)}]}}), "not both"),
    ] {
        let e = loft(&mut s, "Bad", params.clone()).unwrap_err().to_string();
        assert!(e.contains(says), "{params}: {e}");
        assert_eq!(s.doc.features.len(), before, "{params}");
    }
}

/// The edges of a part that was moved and turned are followed where they are shown (#15267),
/// whether its position is captured or not, from the root and from another component.
#[test]
fn a_rail_edge_of_a_moved_part_is_followed_where_it_is_shown() {
    for active in ["root", "Part", "Other"] {
        for captured in [true, false] {
            let case = format!("{active} active, captured {captured}");
            let mut s = setup();
            run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
            plates(&mut s);
            // Half a turn about the z axis: the edges are at x = -r(z).
            run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "axis": [0, 0, 1], "angle": "180 deg", "capture": captured}));
            run(&mut s, "component.activate", json!({"component": "root"}));
            if active == "Other" {
                run(&mut s, "component.create", json!({"name": "Other", "grounded": false}));
                run(&mut s, "occurrence.move", json!({"occurrence": "Other:1", "translate": [-20, 30, 7], "axis": [0, 0, 1], "angle": "45 deg"}));
            }
            if active != "root" {
                run(&mut s, "component.activate", json!({"component": active}));
            }
            let at = |z: f64| [-on_edge(z)[0], 0.0, z];
            let rails = json!([{"curves": [{"edge": at(10.0), "body": "Lower"}, {"edge": at(30.0), "body": "Upper"}]}]);
            loft(&mut s, "Turned", json!({"rails": rails})).unwrap_or_else(|e| panic!("{case}: {e}"));
            let world = s.world_state().unwrap();
            let shown = world.body("Turned").unwrap().mesh();
            let far = shown.positions.iter().map(|q| q.x).fold(f64::INFINITY, f64::min);
            assert!((far + 15.0).abs() < 1e-2, "{case}: the loft reaches x = {far}");
        }
    }
}

/// The reporter's 10 m hull half (#17014): three sections, one spline each (the bow a control
/// point spline, the middle and the stern fit point splines), along two rails, as the design was
/// saved. The app tells the kernel which spans come from one sketch curve, and the surface loft
/// is one face; it was three, meeting at 10.5° and 16.7°.
#[test]
fn a_hull_through_one_spline_a_section_is_one_face() {
    let script: Value = serde_json::from_str(include_str!("../../../../../tests/loft/hull-loft.json")).unwrap();
    let mut s = crate::session();
    s.run_script(&script).unwrap();
    assert_eq!(s.world_state().unwrap().body("Body1").unwrap().body.face_count(), 1);
}

/// Three ellipses along a straight rail and a spline rail, the third on a plane tilted 25° about
/// the straight rail's end (the shape of T-3530's surface loft, #25934): from the second section
/// to the third the straight rail runs only 4 mm. Each ellipse is one run of one curve (#17014),
/// and with the sections' spacing along the loft measured at that run's start alone, the plain
/// loft between the stations rose past the third section at the straight rail, whose stations
/// there "turned back". Measured at the matched pieces, the loft builds through its runs, as a
/// sheet and as a solid. Both pass through every section: from x = 0 (the straight rail, the
/// ellipses' near ends) out to the tilted ellipse's far end, and from z = 0 up to that end.
#[test]
fn a_loft_to_a_tilted_ellipse_along_two_rails_builds() {
    let mut s = crate::session();
    let (c, sn) = (25f64.to_radians().det_cos(), 25f64.to_radians().det_sin());
    for (name, z, x_dir, half, minor) in
        [("E1", 0.0, [1.0, 0.0, 0.0], 35.0, 25.0), ("E2", 200.0, [1.0, 0.0, 0.0], 45.0, 55.0), ("E3", 204.0, [c, 0.0, sn], 50.0, 54.0)]
    {
        let major = 2.0 * half;
        run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": [0.0, 0.0, z], "x_dir": x_dir, "y_dir": [0, 1, 0]}}));
        run(&mut s, "sketch.ellipse", json!({"center": [half, 0.0], "major": [major, 0.0], "minor_radius": minor}));
        run(&mut s, "sketch.finish", json!({}));
    }
    // Seen from −Y, x along X and y up Z: the spline through the ellipses' far ends, the line
    // through their near ends.
    let far = [100.0 * c, 204.0 + 100.0 * sn];
    run(&mut s, "sketch.create", json!({"name": "Rails", "plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[70.0, 0.0], [74.9, 55.7], [90.0, 200.0], far]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, 204]]}));
    run(&mut s, "sketch.finish", json!({}));
    let p = |body: &str| {
        json!({
            "sections": [{"sketch": "E1"}, {"sketch": "E2"}, {"sketch": "E3"}],
            "rails": [{"sketch": "Rails", "curves": ["s1"]}, {"sketch": "Rails", "curves": ["l1"]}],
            "body_name": body,
        })
    };
    run(&mut s, "surface.loft", p("Sheet"));
    let mut solid = p("Solid");
    solid.as_object_mut().unwrap().insert("operation".into(), json!("new"));
    run(&mut s, "solid.loft", solid);
    for body in ["Sheet", "Solid"] {
        let m = measure(&s, body);
        assert!(m.bbox.min.x.abs() < 0.05 && m.bbox.min.z.abs() < 0.05, "{body}: {:?}", m.bbox);
        assert!(m.bbox.max.x > far[0] - 0.05 && m.bbox.max.z > far[1] - 0.05, "{body}: {:?}", m.bbox);
    }
    assert!(measure(&s, "Solid").volume > 0.0);
}

#[test]
fn different_piece_counts_and_arc_weights_with_three_rails() {
    let mut s = Session::default();
    for (name, z, bulge) in [("Lower", 0, 10), ("Upper", 20, 8)] {
        run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        run(&mut s, "sketch.arc.three_point", json!({"start": [10, 0], "end": [0, 10], "through": [bulge, bulge], "id": "bow"}));
        let points = if z == 0 { json!([[0, 10], [-10, 0], [0, -10], [10, 0]]) } else { json!([[0, 10], [-5, 5], [-10, 0], [0, -10], [10, 0]]) };
        run(&mut s, "sketch.line", json!({"points": points, "infer": false}));
        run(&mut s, "sketch.finish", json!({}));
    }
    run(&mut s, "sketch.create", json!({"name": "Guides", "plane": "XY"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let ids: Vec<String> = [[10, 0], [0, 10], [0, -10]]
        .iter()
        .map(|[x, y]| run(&mut s, "sketch.spline3d", json!({"points": [[x, y, 0], [x, y, 20]]}))["curves"][0].as_str().unwrap().to_string())
        .collect();
    run(&mut s, "sketch.finish", json!({}));
    let rails: Vec<_> = ids.iter().map(|id| json!({"sketch": "Guides", "curves": [id]})).collect();
    run(
        &mut s,
        "solid.loft",
        json!({"sections": [{"sketch": "Lower"}, {"sketch": "Upper"}], "operation": "new", "body_name": "Railed", "rails": rails}),
    );
    let m = measure(&s, "Railed");
    assert!(m.volume > 4000.0);
    assert!((m.bbox.min.z).abs() < 1e-6 && (m.bbox.max.z - 20.0).abs() < 1e-6);
}

/// Two regions share a divider which disappears from each merged outline. The third
/// guide ends on that divider, 4/sqrt(2) mm from the outer straight sides.
/// Different arc weights require the exact common-denominator covering path.
#[test]
fn an_internal_divider_rail_is_refused_before_covering_within_budget() {
    let mut s = Session::default();
    for (name, z, bulge) in [("Foot", 0, 12), ("Head", 24, 9)] {
        run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        run(&mut s, "sketch.arc.three_point", json!({"start": [12, 0], "end": [0, 12], "through": [bulge, bulge], "id": "round"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 12], [-12, 0], [0, -12], [12, 0]], "infer": false}));
        run(&mut s, "sketch.line", json!({"points": [[0, 12], [0, -12]], "infer": false, "ids": ["divider"]}));
        run(&mut s, "sketch.finish", json!({}));
    }
    run(&mut s, "sketch.create", json!({"name": "Paths", "plane": "XZ"}));
    run(&mut s, "sketch.line", json!({"points": [[12, 0], [12, -24]], "ids": ["right"]}));
    let left =
        run(&mut s, "sketch.spline.fit_point", json!({"points": [[-12, 0], [-14, -12], [-12, -24]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"name": "InnerPath", "plane": {"origin": [0, 8, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, 24]], "ids": ["inside"]}));
    run(&mut s, "sketch.finish", json!({}));
    // A deterministic poll budget, independent of machine load and build profile.
    let (answer, spent) = solidcraft_kernel::within_polls(1_000, || {
        s.execute("solid.loft", &json!({
        "sections": [{"sketch": "Foot"}, {"sketch": "Head"}], "operation": "new",
        "rails": [{"sketch": "Paths", "curves": ["right"]}, {"sketch": "Paths", "curves": [left]}, {"sketch": "InnerPath", "curves": ["inside"]}]
    }))
    });
    assert!(!spent, "rail admission exhausted the operation budget");
    let error = answer.unwrap_err().to_string();
    assert!(error.contains("a guide rail crosses a section's plane away from its curves: a rail has to pass through every section"), "{error}");
}

/// The half nose of #7746, as reported: six sections on XZ (y = 0 to 128), each a line along the
/// flat bottom (z = 10), a control point spline over the top and a line down the inner side on
/// x = 0, lofted with a fit point spline rail over the tops (on YZ, so in x = 0) and one along
/// the bottom corners (on XY at z = 10), or without rails.
fn half_nose(s: &mut Session, rails: bool) {
    // name, y, half width, height (the XZ sketch's y runs down world Z)
    let sections = [
        ("Q0", 0.0, 21.0, 40.0),
        ("Q1", 30.0, 19.5, 39.0),
        ("Q2", 60.0, 16.5, 36.0),
        ("Q3", 90.0, 12.5, 31.0),
        ("Q4", 115.0, 8.5, 23.0),
        ("Q5", 128.0, 5.5, 18.0),
    ];
    if rails {
        let top: Vec<[f64; 2]> = sections.iter().map(|(_, y, _, h)| [*y, *h]).collect();
        let side: Vec<[f64; 2]> = sections.iter().map(|(_, y, w, _)| [*w, *y]).collect();
        for (name, plane, points) in [("TopRail", json!("YZ"), top), ("SideRail", json!("XY"), side)] {
            let offset = if name == "SideRail" { "10 mm" } else { "0 mm" };
            run(s, "sketch.create", json!({"plane": plane, "offset": offset, "name": name}));
            run(s, "sketch.spline.fit_point", json!({"points": points}));
            run(s, "sketch.finish", json!({}));
        }
    }
    for (name, y, w, h) in sections {
        run(s, "sketch.create", json!({"plane": "XZ", "offset": format!("{y} mm"), "name": name}));
        run(s, "sketch.line", json!({"points": [[0.0, -10.0], [w, -10.0]]}));
        run(s, "sketch.spline.control_point", json!({"points": [[w, -10.0], [w, -10.0 - 0.55 * (h - 10.0)], [0.55 * w, -h], [0.0, -h]]}));
        run(s, "sketch.line", json!({"points": [[0.0, -h], [0.0, -10.0]]}));
        run(s, "sketch.finish", json!({}));
    }
    let mut p = json!({
        "sections": sections.iter().map(|(name, ..)| json!({"sketch": name})).collect::<Vec<_>>(),
        "operation": "new",
        "body_name": "Nose",
        "name": "HalfNose",
    });
    if rails {
        p.as_object_mut().unwrap().insert("rails".into(), json!([{"sketch": "TopRail", "curves": ["s1"]}, {"sketch": "SideRail", "curves": ["s1"]}]));
    }
    run(s, "solid.loft", p);
}

/// The half nose of #7746 mirrored about YZ with combine: one body, the two halves meeting on
/// x = 0, twice the half's volume. With the rails the stations used to turn about the loft's
/// direction, tilting the inner side up to 0.04 mm past x = 0; the union of the halves, no
/// longer meeting on one plane, was refused (and before that hung). Each line of lines in the
/// sections lies in a plane (x = 0, z = 10) a rail lies in, so the stations are sized along x and
/// z instead and the inner side stays on x = 0. Without rails the plain loft keeps it there too.
#[test]
fn a_half_nose_lofted_along_rails_joins_its_mirror_image_on_x_0() {
    for rails in [true, false] {
        let mut s = crate::session();
        half_nose(&mut s, rails);
        let half = measure(&s, "Nose");
        assert!(half.bbox.min.x.abs() <= 1e-9, "rails {rails}: the half reaches {:?}", half.bbox);
        assert!((half.bbox.min.z - 10.0).abs() <= 1e-9, "rails {rails}: the bottom reaches {:?}", half.bbox);
        assert!((half.bbox.max.x - 21.0).abs() <= 1e-6, "rails {rails}: {:?}", half.bbox);
        // the inner side a plane on x = 0 and the bottom one on z = 10
        let world = s.world_state().unwrap();
        let b = &world.body("Nose").unwrap().body;
        let planes: Vec<_> = (0..b.face_count())
            .filter_map(|i| match solidcraft_kernel::face_surface(b, i) {
                Some(solidcraft_kernel::FaceSurface::Plane { normal, point }) => Some((normal, point)),
                _ => None,
            })
            .collect();
        let inner = planes.iter().any(|(n, p)| n.x.abs() >= 1.0 - 1e-12 && p.x.abs() <= 1e-9);
        let bottom = planes.iter().any(|(n, p)| n.z.abs() >= 1.0 - 1e-12 && (p.z - 10.0).abs() <= 1e-9);
        assert!(inner && bottom, "rails {rails}: plane faces {planes:?}");
        run(&mut s, "solid.mirror", json!({"bodies": ["Nose"], "plane": "YZ", "combine": true, "name": "MirrorJoin"}));
        assert_eq!(s.model.state().bodies.len(), 1, "rails {rails}: the halves did not join");
        assert_eq!(
            solidcraft_kernel::failing_check(&s.world_state().unwrap().body("Nose").unwrap().body).unwrap(),
            solidcraft_kernel::Checked::Passed,
            "rails {rails}"
        );
        let whole = measure(&s, "Nose");
        assert!((whole.volume - 2.0 * half.volume).abs() <= 1e-6 * whole.volume, "rails {rails}: {} against twice {}", whole.volume, half.volume);
        assert!((whole.bbox.min.x + whole.bbox.max.x).abs() <= 1e-6, "rails {rails}: {:?}", whole.bbox);
    }
}

/// 0.69.0 rejects the guided command, so the rail was added to the plain G1
/// document before saving it with the release CLI (--allow-errors). Its cache
/// contains the refusal and only Support. Opening must build the missing sheet.
#[test]
fn guided_g1_loft_refused_by_0_69_0_builds_on_open() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/guided-g1-loft-0.69.0.sc");
    let mut opened = Session::default();
    run(&mut opened, "doc.open", json!({"path": path}));
    let messages = opened.settle_recheck(true);
    // The straight guide extends the 10 mm edge from z = 10 to z = 40.
    let area = measure(&opened, "TangentSheet").area;
    assert!((area - 300.0).abs() < 1e-4, "{area} mm² after opening: {messages:?}");
}

/// Our own airfoil, two cubic Bezier sides with the front edge at x = 0 and 40 long, at each height
/// of `equal`, and 0.8 as large, 20 aside, at z 120, lofted along one rail: straight up the front
/// edges to z 100, then the cubic Bezier `turn` to the tip's.
fn wing(equal: &[f64], turn: [[f64; 2]; 4]) -> f64 {
    let mut s = crate::session();
    let upper = [[0.0, 0.0], [0.0, 6.0], [15.0, 6.0], [40.0, 0.0]];
    let lower = [[40.0, 0.0], [15.0, -2.0], [0.0, -2.0], [0.0, 0.0]];
    let sections = equal.iter().map(|&z| (z, 1.0, 0.0)).chain([(120.0, 0.8, 20.0)]);
    let mut names = Vec::new();
    for (z, scale, shift) in sections {
        let name = format!("Z{z}");
        run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        for side in [upper, lower] {
            let points: Vec<_> = side.iter().map(|[x, y]| [shift + scale * x, scale * y]).collect();
            run(&mut s, "sketch.spline.control_point", json!({"points": points}));
        }
        run(&mut s, "sketch.finish", json!({}));
        names.push(json!({"sketch": name}));
    }
    run(&mut s, "sketch.create", json!({"name": "Guide", "plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, 100]]}));
    run(&mut s, "sketch.spline.control_point", json!({"points": turn}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.loft",
        json!({
            "sections": names,
            "rails": [{"sketch": "Guide", "curves": ["l1", "s1"]}],
            "exact_regions": true, "operation": "new", "body_name": "Wing"
        }),
    );
    measure(&s, "Wing").volume
}

/// A distant taper must not pinch the straight span between equal airfoils: with a rail that turns
/// a corner at the last of them, with one that leaves it smoothly, and with three equal airfoils
/// before the taper.
///
/// Green's theorem on the two cubic Beziers gives area 162 mm²: `|1/2 integral(x y' - y x') dt|`.
/// The tip's area is 0.8² times this. The rail's length lies between its endpoint chords and its
/// control polygon, so a volume inside the *inner* interval below is also between the least area
/// and the largest, each times the rail's own length.
#[test]
fn a_single_rail_airfoil_loft_keeps_the_equal_sections_span() {
    let corner: [[f64; 2]; 4] = [[0.0, 100.0], [12.0, 100.0 + 20.0 / 3.0], [20.0, 100.0 + 40.0 / 3.0], [20.0, 120.0]];
    let smooth: [[f64; 2]; 4] = [[0.0, 100.0], [0.0, 100.0 + 20.0 / 3.0], [20.0, 100.0 + 40.0 / 3.0], [20.0, 120.0]];
    let maximum = 162.0 * (100.0 + 800.0_f64.sqrt());
    for (equal, turn) in [(&[0.0, 100.0][..], corner), (&[0.0, 100.0], smooth), (&[0.0, 50.0, 100.0], corner)] {
        let polygon: f64 = turn.windows(2).map(|w| ((w[1][0] - w[0][0]).det_powi(2) + (w[1][1] - w[0][1]).det_powi(2)).sqrt()).sum();
        let minimum = 0.8 * 0.8 * 162.0 * (100.0 + polygon);
        let volume = wing(equal, turn);
        assert!(volume >= minimum && volume <= maximum, "{equal:?} {turn:?}: volume {volume} outside [{minimum}, {maximum}]");
        // The unchanged straight span alone contributes 100 * 162 mm³.
        assert!(volume >= 100.0 * 162.0, "{equal:?} {turn:?}: the equal sections' span pinched: {volume}");
    }
}

/// A pipe of radius 5 round a quarter bend of radius 30: four circles, each square to the bend,
/// lofted along the arc on its outside, of radius 35. Pappus: the volume is the circle's area
/// times the way of its centre, `25 pi * 15 pi`. No section is another one shifted, so the
/// stations are on the curve through all four, which strays little from the bend.
#[test]
fn a_pipe_lofted_round_a_bend_along_one_rail_keeps_its_size() {
    let mut s = crate::session();
    let half = 3.0_f64.sqrt() / 2.0;
    for (name, x, y) in [("A", 1.0, 0.0), ("B", half, 0.5), ("C", 0.5, half), ("D", 0.0, 1.0)] {
        run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": [30.0 * x, 30.0 * y, 0], "x_dir": [x, y, 0], "y_dir": [0, 0, 1]}}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5}));
        run(&mut s, "sketch.finish", json!({}));
    }
    run(&mut s, "sketch.create", json!({"name": "Outside", "plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [35, 0], "end": [0, 35], "id": "bend"}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.loft",
        json!({
            "sections": [{"sketch": "A"}, {"sketch": "B"}, {"sketch": "C"}, {"sketch": "D"}],
            "rails": [{"sketch": "Outside", "curves": ["bend"]}],
            "operation": "new", "body_name": "Pipe"
        }),
    );
    let true_volume = 25.0 * PI * 15.0 * PI;
    let pipe = measure(&s, "Pipe").volume;
    assert!((pipe - true_volume).abs() < 0.02 * true_volume, "{pipe} against {true_volume}");
}

/// #26060: a pipe of radius 5.229148 that runs 11.146052 straight on and then round a quarter bend
/// of radius 22.092426 up to its end, lofted along one rail on the outside: a circle at each end of
/// the run, half way round the bend, and at its end. Pappus: the volume is the circle's area times
/// the way of its centre, 11.146052 + 22.092426 pi / 2, 3938.6 mm3. The two circles of the run are
/// one shape shifted, and the last one has a neighbour on one side only: where the loft arrived
/// there along the straight line from the circle before, the pipe bulged to 4342.
#[test]
fn a_pipe_that_ends_in_its_bend_keeps_its_size() {
    let mut s = crate::session();
    let (r, run_on, bend) = (5.229148, 11.146052, 22.092426);
    let half = 0.5_f64.sqrt();
    // the bend's centre is at (-bend, run_on), and the pipe turns from +y to -x
    let round = |radius: f64, x: f64, y: f64| [radius * x - bend, run_on + radius * y];
    for (name, x, y, start) in [("S0", 1.0, 0.0, true), ("S1", 1.0, 0.0, false), ("S2", half, half, false), ("S3", 0.0, 1.0, false)] {
        let at = if start { [0.0, 0.0] } else { round(bend, x, y) };
        run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": [at[0], at[1], 0], "x_dir": [x, y, 0], "y_dir": [0, 0, 1]}}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": r}));
        run(&mut s, "sketch.finish", json!({}));
    }
    run(&mut s, "sketch.create", json!({"name": "Outside", "plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    run(&mut s, "sketch.line", json!({"points": [[r, 0], [r, run_on]]}));
    // each half of the bend by three points: its angles are 0, 22.5, 45, 67.5 and 90 degrees
    let (long, short) = ((0.5 + half / 2.0).sqrt(), (0.5 - half / 2.0).sqrt());
    let on = |x: f64, y: f64| round(bend + r, x, y);
    run(&mut s, "sketch.arc.three_point", json!({"start": [r, run_on], "through": on(long, short), "end": on(half, half), "id": "first"}));
    run(&mut s, "sketch.arc.three_point", json!({"start": on(half, half), "through": on(short, long), "end": on(0.0, 1.0), "id": "second"}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.loft",
        json!({
            "sections": [{"sketch": "S0"}, {"sketch": "S1"}, {"sketch": "S2"}, {"sketch": "S3"}],
            "rails": [{"sketch": "Outside", "curves": ["l1", "first", "second"]}],
            "operation": "new", "body_name": "Pipe"
        }),
    );
    let true_volume = PI * r * r * (run_on + bend * PI / 2.0);
    let pipe = measure(&s, "Pipe").volume;
    assert!((pipe - true_volume).abs() < 0.07 * true_volume, "{pipe} against {true_volume}");
}

/// #41386: three circles on planes square to a quarter arc of radius `r`, each `r / 5` across and
/// touching the arc from the inside, at 0°, `at` and 90° along it, `off` further in the middle, and
/// `Bent` lofted through them along the arc.
fn bent_along_a_quarter_arc(r: f64, at: f64, off: f64) -> (Session, Result<Value, String>) {
    let mut s = crate::session();
    let half = r * 0.5_f64.sqrt();
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Rail"}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [r, 0], "through": [half, half], "end": [0, r], "id": "arc"}));
    run(&mut s, "sketch.finish", json!({}));
    for (name, degrees, off) in [("S0", 0.0, 0.0), ("S1", at, off), ("S2", 90.0, 0.0)] {
        let (sin, cos) = f64::to_radians(degrees).det_sin_cos();
        let plane = json!({"origin": [r * cos, 0, r * sin], "x_dir": [-cos, 0, -sin], "y_dir": [0, 1, 0]});
        run(&mut s, "sketch.create", json!({"plane": plane, "name": name}));
        run(&mut s, "sketch.circle.center", json!({"center": [r / 10.0 + off, 0], "radius": r / 10.0}));
        run(&mut s, "sketch.finish", json!({}));
    }
    let loft = json!({
        "sections": [{"sketch": "S0"}, {"sketch": "S1"}, {"sketch": "S2"}],
        "rails": [{"sketch": "Rail", "curves": ["arc"]}],
        "operation": "new", "body_name": "Bent"
    });
    let made = s.execute("solid.loft", &loft).map_err(|e| e.to_string());
    (s, made)
}

/// #41386: a loft along an arc every section touches exactly builds at any size. At 20 mm it was
/// refused with the middle circle at 5° to 75°, as 0.006 to 0.010 mm off the arc.
///
/// The volume, worked out beside the program for an arc of radius 1. The middles C(v) and the
/// touching points P(v) of the circles run on parabolas through those of the three sections, v
/// going as the straight way between the sections' first points. The circle at v is moved along
/// the way C'(v) and sized across it, so that P(v) lands where the arc crosses the plane through
/// P(v) whose normal turns evenly from one section's to the next's; it is then an ellipse with
/// half axes a(v) in the arc's plane and b(v) across it, and the volume is the integral of
/// pi b |a x dC|. That gives 0.0704403 with the middle circle at 5°, 0.0652653 at 10° and
/// 0.0493252 at 45°, times r^3. The loft follows the arc by chords up to 0.01 mm inside it, so its
/// volume lies between that and the same integral along an arc 0.01 mm smaller, the second number.
#[test]
fn a_small_loft_along_an_arc_every_section_touches_builds() {
    for (r, at, on_the_arc, inside) in [
        (20.0, 5.0, 0.0704403, 0.0698790),
        (20.0, 10.0, 0.0652653, 0.0647252),
        (20.0, 45.0, 0.0493252, 0.0488550),
        (100.0, 5.0, 0.0704403, 0.0703279),
        (400.0, 5.0, 0.0704403, 0.0704122),
    ] {
        let (s, made) = bent_along_a_quarter_arc(r, at, 0.0);
        made.unwrap_or_else(|e| panic!("{r} mm, {at}°: {e}"));
        let world = s.world_state().unwrap();
        let body = &world.body("Bent").unwrap().body;
        assert_eq!(solidcraft_kernel::failing_check(body).unwrap(), solidcraft_kernel::Checked::Passed, "{r} mm, {at}°");
        let volume = measure(&s, "Bent").volume / (r * r * r);
        assert!((inside..=on_the_arc).contains(&volume), "{r} mm, {at}°: {volume}");
    }
    // the seventeen places of the report
    for at in (5..=85).step_by(5) {
        let (_, made) = bent_along_a_quarter_arc(20.0, f64::from(at), 0.0);
        assert!(made.is_ok(), "{at}°: {made:?}");
    }
    // a circle that is off the arc is still refused
    let (_, made) = bent_along_a_quarter_arc(20.0, 5.0, 0.1);
    assert!(made.as_ref().is_err_and(|e| e.contains("crosses section 2's plane")), "{made:?}");
}

/// Issue #35852: a spline guide rail whose second section meets it between fit points (via a
/// `sketch.intersect` link onto the rail) must build instead of being refused for chord sagitta
/// of the rail's coarse polyline; and when a rail truly misses a section while the other end of
/// the rail sits closer to section 1, the refusal must name the section that actually failed.
#[test]
fn a_spline_guide_rail_builds_when_a_section_meets_it_between_fit_points() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rail"}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[0, 0], [4, 3], [10, 0]]}));
    run(&mut s, "sketch.finish", json!({}));

    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Start"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [2, 1], [2, -1]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));

    run(&mut s, "sketch.create", json!({"plane": "YZ", "offset": 6, "name": "Middle"}));
    run(&mut s, "sketch.intersect", json!({"refs": [{"sketch": "Rail", "curve": "s1"}]}));
    run(&mut s, "sketch.line", json!({"points": ["p1", [8, 2], [8, -2]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));

    run(
        &mut s,
        "solid.loft",
        json!({"sections": [{"sketch": "Start"}, {"sketch": "Middle"}], "rails": [{"sketch": "Rail", "curves": ["s1"]}], "body_name": "Leaf"}),
    );
    let world = s.world_state().unwrap();
    let body = &world.body("Leaf").unwrap().body;
    assert_eq!(solidcraft_kernel::failing_check(body).unwrap(), solidcraft_kernel::Checked::Passed);
    let m = measure(&s, "Leaf");
    assert!(m.volume > 0.0, "volume {}", m.volume);
    assert!(m.bbox.min.x.abs() < 1e-6 && (m.bbox.max.x - 6.0).abs() < 1e-6, "{:?}", m.bbox);

    // Surface loft along the same spline rail meeting section 2 between fit points also builds.
    {
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rail"}));
        run(&mut s, "sketch.spline.fit_point", json!({"points": [[0, 0], [4, 3], [10, 0]]}));
        run(&mut s, "sketch.finish", json!({}));

        run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Start"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [2, 1]], "ids": ["l"]}));
        run(&mut s, "sketch.finish", json!({}));

        run(&mut s, "sketch.create", json!({"plane": "YZ", "offset": 6, "name": "Middle"}));
        run(&mut s, "sketch.intersect", json!({"refs": [{"sketch": "Rail", "curve": "s1"}]}));
        run(&mut s, "sketch.line", json!({"points": ["p1", [8, 2]], "ids": ["l"]}));
        run(&mut s, "sketch.finish", json!({}));

        run(
            &mut s,
            "surface.loft",
            json!({
                "sections": [{"sketch": "Start", "curves": ["l"]}, {"sketch": "Middle", "curves": ["l"]}],
                "rails": [{"sketch": "Rail", "curves": ["s1"]}],
                "body_name": "LeafSheet",
            }),
        );
        let sheet = measure(&s, "LeafSheet");
        assert!(sheet.area > 0.0, "area {}", sheet.area);
    }

    // Arc guide rail meeting section 2 mid-arc via sketch.intersect also builds.
    {
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "ArcRail"}));
        run(&mut s, "sketch.arc.three_point", json!({"start": [0, 0], "through": [5, 4], "end": [10, 0], "id": "a"}));
        run(&mut s, "sketch.finish", json!({}));

        run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Start"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [2, 1], [2, -1]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));

        run(&mut s, "sketch.create", json!({"plane": "YZ", "offset": 6, "name": "Middle"}));
        run(&mut s, "sketch.intersect", json!({"refs": [{"sketch": "ArcRail", "curve": "a"}]}));
        run(&mut s, "sketch.line", json!({"points": ["p1", [8, 2], [8, -2]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));

        run(
            &mut s,
            "solid.loft",
            json!({"sections": [{"sketch": "Start"}, {"sketch": "Middle"}], "rails": [{"sketch": "ArcRail", "curves": ["a"]}], "body_name": "ArcLeaf"}),
        );
        let m = measure(&s, "ArcLeaf");
        assert!(m.volume > 0.0, "volume {}", m.volume);
        // The arc (chord 10, 4 high: radius (25 + 16) / 8 round (5, 4 - radius)) crosses x = 6 at
        // this height, and the body has its corner there.
        let radius: f64 = 41.0 / 8.0;
        let crossing = Vec3::new(6.0, 4.0 - radius + (radius * radius - 1.0).sqrt(), 0.0);
        let world = s.world_state().unwrap();
        let body = &world.body("ArcLeaf").unwrap().body;
        assert_eq!(solidcraft_kernel::failing_check(body).unwrap(), solidcraft_kernel::Checked::Passed);
        let corners: Vec<_> = body.try_record().unwrap().vertices.iter().map(|v| Vec3::from(v.point)).collect();
        assert!(corners.iter().any(|c| (*c - crossing).length() < 1e-6), "no corner at {crossing:?}: {corners:?}");
    }

    // When a rail passes through section 1 and misses section 2, the refusal names section 2 even
    // when the rail's opposite end sits closer to section 1 than its start end.
    {
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rail"}));
        // Rail runs from x = -10 through (0, 0) (section 1) to (6, 4) (missing section 2 at
        // y = 0) and back across x = 0 at (0, 4) to (-1, 4). Its end (-1, 4) is ~1 mm from
        // section 1's plane, closer than its start (-10, 0) at 10 mm, so the reversed direction
        // is tried first and crosses section 1 off-outline at (0, 4) (failing section 1), while
        // the forward direction passes section 1 at (0, 0) and fails section 2.
        run(&mut s, "sketch.line", json!({"points": [[-10, 0], [0, 0], [6, 4], [-1, 4]], "ids": ["l1", "l2", "l3"]}));
        run(&mut s, "sketch.finish", json!({}));

        run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "S1"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [2, 1], [2, -1]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));

        run(&mut s, "sketch.create", json!({"plane": "YZ", "offset": 6, "name": "S2"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [2, 1], [2, -1]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));

        let err = s
            .execute(
                "solid.loft",
                &json!({"sections": [{"sketch": "S1"}, {"sketch": "S2"}], "rails": [{"sketch": "Rail", "curves": ["l1", "l2", "l3"]}]}),
            )
            .unwrap_err()
            .to_string();
        assert!(err.contains("section 2"), "expected section 2 refusal, got: {err}");
    }
}

/// A weighted spline as a guide rail (#34064) meets a section between its samples as an arc does
/// (#35852). The rail is a quarter circle of radius 10 from (0, 0) over to (10 √2, 0), a cubic
/// whose weights are even or 1e6 apart (the same curve): it crosses x = 6 at
/// y = √(100 − (6 − 5√2)²) − 5√2 = 2.8714, its samples 0.0024 mm under that, three times what the
/// loft allows. The loft builds, with its corner there.
///
/// Its volume by hand: the outline (area 2) keeps its corner on the rail while its centroid, 4/3
/// above the corner at both ends, runs straight from one section to the other. So at x it is
/// scaled by 1 - (rail(x) - 2.8714 x / 6) / (4/3), and the integral of 2 scale² from 0 to 6 is
/// 5.8284. The samples of either rail are within 0.01 mm of the circle; a rail 0.01 mm higher
/// halfway gives 5.7582.
#[test]
fn a_weighted_spline_guide_rail_builds_when_a_section_meets_it_between_samples() {
    let half = 50f64.sqrt();
    let height = (100.0 - (6.0 - half) * (6.0 - half)).sqrt() - half;
    let loft = |command: &str, curve: Value, id: &str| {
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rail"}));
        run(&mut s, command, curve);
        run(&mut s, "sketch.finish", json!({}));
        for (name, x, y) in [("Start", 0.0, 0.0), ("Middle", 6.0, height)] {
            run(&mut s, "sketch.create", json!({"plane": "YZ", "offset": x, "name": name}));
            run(&mut s, "sketch.line", json!({"points": [[y, 0], [y + 2.0, 1], [y + 2.0, -1]], "closed": true}));
            run(&mut s, "sketch.finish", json!({}));
        }
        let sections = json!([{"sketch": "Start"}, {"sketch": "Middle"}]);
        run(&mut s, "solid.loft", json!({"sections": sections, "rails": [{"sketch": "Rail", "curves": [id]}], "body_name": "B"}));
        let world = s.world_state().unwrap();
        let body = &world.body("B").unwrap().body;
        assert_eq!(solidcraft_kernel::failing_check(body).unwrap(), solidcraft_kernel::Checked::Passed);
        let crossing = Vec3::new(6.0, height, 0.0);
        let corners: Vec<_> = body.try_record().unwrap().vertices.iter().map(|v| Vec3::from(v.point)).collect();
        assert!(corners.iter().any(|c| (*c - crossing).length() < 1e-6), "no corner at {crossing:?}: {corners:?}");
        measure(&s, "B").volume
    };
    let by_hand = |what: &str, volume: f64| assert!((volume - 5.8284).abs() < 0.0703, "{what}: {volume}");
    let along_arc = loft("sketch.arc.three_point", json!({"start": [0, 0], "through": [half, 10.0 - half], "end": [2.0 * half, 0], "id": "a"}), "a");
    by_hand("arc", along_arc);
    // The conic (0, 0), (5√2, 5√2), (10√2, 0) of weight 1/√2, raised to a cubic.
    let root = std::f64::consts::SQRT_2;
    let (near, inner) = (root * half / (1.0 + root), (1.0 + root) / 3.0);
    let points = json!([[0, 0], [near, near], [2.0 * half - near, near], [2.0 * half, 0]]);
    for ratio in [1.0, 0.01] {
        let weights = [1.0, inner * ratio, inner * ratio * ratio, ratio * ratio * ratio];
        let spline = json!({"points": points, "degree": 3, "knots": [0, 0, 0, 0, 1, 1, 1, 1], "weights": weights});
        let volume = loft("sketch.spline.control_knots", spline, "s1");
        by_hand(&format!("weights {ratio} apart"), volume);
    }
}

/// The connector dots of a loft along a rail lie on the body's seam: they are paired by the rail as
/// the body took it. Circles of radius 48 at z = 0 and 100 and one between them at z = 20.165, along
/// an arc that leans 40 degrees round the axis and bulges 6 mm. A rail meets a section within 1e-4 of
/// the loft's size, 0.0169 mm, and the arc's samples run 0.003 mm inside it at that height. With the
/// middle circle 0.0185 mm inside the arc only the samples meet it; 0.015 mm outside, only the arc's
/// exact crossing does.
#[test]
fn the_connector_dots_of_a_loft_along_a_leaning_rail_lie_on_its_seam() {
    let lean = 40f64.to_radians();
    let from = Vec3::new(48.0 * lean.det_cos(), -48.0 * lean.det_sin(), 0.0);
    let to = Vec3::new(48.0, 0.0, 100.0);
    let (half, middle) = ((to - from) * 0.5, (from + to) * 0.5);
    let out = Vec3::new(middle.x, middle.y, 0.0);
    // (square to the chord, as the chord's horizontal part is square to `out`)
    let (along, out) = (half * (1.0 / half.length()), out * (1.0 / out.length()));
    let (chord, bulge) = (half.length(), 6.0);
    let radius = (chord * chord + bulge * bulge) / (2.0 * bulge);
    // The arc at z = 20.165: its place along the chord gives its height over it.
    let place = (20.165 - middle.z) / along.z;
    let on_arc = middle + along * place + out * ((radius * radius - place * place).sqrt() - (radius - bulge));
    let reach = on_arc.x.det_hypot(on_arc.y);
    for off in [-0.0185, 0.015] {
        let mut s = crate::session();
        for (name, z, r) in [("Low", 0.0, 48.0), ("Mid", 20.165, reach + off), ("High", 100.0, 48.0)] {
            run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
            run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": r}));
            run(&mut s, "sketch.finish", json!({}));
        }
        let at = |v: Vec3| json!([v.x, v.y, v.z]);
        run(&mut s, "sketch.create", json!({"name": "Rail", "plane": {"origin": at(middle), "x_dir": at(along), "y_dir": at(out)}}));
        run(&mut s, "sketch.arc.three_point", json!({"start": [-chord, 0], "through": [0, bulge], "end": [chord, 0], "id": "arc"}));
        run(&mut s, "sketch.finish", json!({}));
        let sections = json!([{"sketch": "Low"}, {"sketch": "Mid"}, {"sketch": "High"}]);
        let params = json!({"sections": sections, "rails": [{"sketch": "Rail", "curves": ["arc"]}], "body_name": "B"});
        let shown = s.loft_handles("solid.loft", &params).unwrap();
        run(&mut s, "solid.loft", params);
        let world = s.world_state().unwrap();
        let query = solidcraft_kernel::query::Query::of(&world.body("B").unwrap().body);
        let edges: Vec<Vec<Vec3>> = (0..64).filter_map(|e| query.edge_points(e, 1e-3)).map(|e| e.into_iter().map(|(_, p)| p).collect()).collect();
        // The seams: edges from the first section to the last.
        let seams: Vec<&Vec<Vec3>> = edges.iter().filter(|e| (e[0].z - e[e.len() - 1].z).abs() > 99.0).collect();
        assert!(!seams.is_empty() && !shown.connectors.is_empty(), "{off}: {} edges, {shown:?}", edges.len());
        for dot in shown.connectors.iter().flat_map(|c| &c.points).map(|p| Vec3::from(p.at)) {
            let gap = seams
                .iter()
                .flat_map(|e| e.windows(2))
                .map(|w| {
                    let d = w[1] - w[0];
                    let t = ((dot - w[0]).dot(d) / d.dot(d)).clamp(0.0, 1.0);
                    (w[0] + d * t - dot).length()
                })
                .fold(f64::INFINITY, f64::min);
            assert!(gap < 0.05, "{off}: the dot at {dot:?} is {gap} mm off the seam");
        }
    }
}

/// Two lofts saved by the 0.69.0 release CLI through circles at z = 0, 85.699 and 100 along an arc
/// rail bulging 12 mm in: the middle circle lies on the arc, and 0.02 mm off it. Both build along
/// the rail's samples. Taking the arc's exact crossing instead moved the first and refused the
/// second (#35968), so that is done only where the samples are refused: opened and rebuilt, both
/// keep the volume 0.69.0 gave them.
#[test]
fn lofts_saved_by_0_69_0_with_a_section_between_a_rail_s_samples_keep_their_shape() {
    for (file, saved) in [("on", 508108.09968745), ("off", 508507.250296995)] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("src/tests/fixtures/loft-rail-section-{file}-its-arc-0.69.0.sc"));
        let (_, kept) = crate::io::read_design_with_stale_model(&std::fs::read(&path).unwrap()).expect("the file holds the body 0.69.0 made");
        let volumes: Vec<f64> = kept.bodies.iter().map(|b| solidcraft_kernel::measure(b).unwrap().volume).collect();
        assert!(volumes.iter().any(|v| (v - saved).abs() < 1e-8 * saved), "{file}, the saved body: {volumes:?}");
        let mut s = crate::session();
        // Opened in a window: the rebuild runs beside it and is taken by `settle_recheck`.
        s.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
        let reply = run(&mut s, "doc.open", json!({"path": path}));
        assert!(s.rechecking(), "{file}: the saved body is compared with a rebuild: {reply}");
        let said = s.settle_recheck(true).join(" ");
        assert!(!s.rechecking() && !said.contains("differently"), "{file}: {said}");
        let rebuilt = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        for (what, s) in [("opened", &s), ("rebuilt", &rebuilt)] {
            let made = measure(s, "B").volume;
            assert!((made - saved).abs() < 1e-8 * saved, "{file}, {what}: {made}, saved {saved}");
        }
    }
}

/// `loft-rails-taper-0.69.0.sc` was saved by the SolidCraft 0.69.0 release CLI: a surface loft
/// ("Loft", body "Skin") through three sections drawn in a 3D sketch, each two lines through three
/// points, and along three straight rails through those points. The sections are the first one,
/// (-20, 0, 0), (10, 20, 40), (40, 0, -10), scaled about (10, 0, 100) by 1, 3/4 and 1/2, and the
/// rails run to that point, so the loft is two flat walls: of the triangles from (10, 0, 100) to
/// the first section's lines, what is left without the half-size triangles at the top, 3/4 of
/// their area. 0.69.0 leant the loft off the rails beside each section (they are not square to
/// it) and made 2126.425270 mm2 of it.
///
/// Opened now it is marked `rails_leaning` and keeps that shape, rebuilt too, without a word about
/// a loft that came out differently. A redefine that changes none of its inputs keeps it too; one
/// that does makes it anew, on its rails, and says so. A new loft is on its rails.
#[test]
fn a_loft_along_three_rails_saved_by_0_69_0_keeps_its_shape_until_it_is_edited() {
    let leaning = |s: &Session| match s.doc.find_feature("Loft").unwrap().kind {
        FeatureKind::Loft { rails_leaning, .. } | FeatureKind::SurfaceLoft { rails_leaning, .. } => rails_leaning,
        _ => panic!("Loft is a loft"),
    };
    let area = |s: &mut Session| run(s, "inspect.measure", json!({"bodies": ["Skin"]}))["bodies"][0]["area_mm2"].as_f64().unwrap();
    let saved = 2126.425269570262;
    // 3/4 of the two triangles (10, 0, 100), (-20, 0, 0), (10, 20, 40) and (10, 0, 100),
    // (10, 20, 40), (40, 0, -10): half the lengths of (-30, 0, -100) x (0, 20, -60) =
    // (2000, -1800, -600) and (0, 20, -60) x (30, 0, -110) = (-2200, -1800, -600).
    let flat = 0.375 * (7_600_000f64.sqrt() + 8_440_000f64.sqrt());
    assert!((saved - flat).abs() > 3.0, "0.69.0 was {} off", saved - flat);

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/loft-rails-taper-0.69.0.sc");
    let mut s = crate::session();
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(leaning(&s), "opened as it was made");
    assert!((area(&mut s) - saved).abs() < 1e-6 * saved, "{}", area(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("differently"), "{said}");
    // Rebuilt from the design alone, and from the design as this build saves it.
    for _ in 0..2 {
        s = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert!(leaning(&s), "the mark is saved");
        assert!((area(&mut s) - saved).abs() < 1e-6 * saved, "rebuilt as 0.69.0 made it: {}", area(&mut s));
    }

    let section = |a: &str, b: &str| json!({"sketch": "Secs", "curves": [a, b]});
    let rail = |c: &str| json!({"sketch": "Rails", "curves": [c]});
    let params = |body: &str| {
        json!({
            "sections": [section("w1", "w2"), section("w3", "w4"), section("w5", "w6")],
            "rails": [rail("w1"), rail("w2"), rail("w3")],
            "body_name": body
        })
    };
    run(&mut s, "surface.loft", params("Fresh"));
    let fresh = run(&mut s, "inspect.measure", json!({"bodies": ["Fresh"]}))["bodies"][0]["area_mm2"].as_f64().unwrap();
    assert!((fresh - flat).abs() < 1e-6 * flat, "a new loft's walls are flat: {fresh}, wanted {flat}");
    assert!((area(&mut s) - saved).abs() < 1e-6 * saved, "the saved loft beside it is left alone");
    // An edit that leaves what it is made from as it was keeps its shape, and says nothing.
    let same = run(&mut s, "timeline.redefine", json!({"feature": "Loft", "command": "surface.loft", "params": params("Skin")}));
    assert!(leaning(&s), "the same loft again");
    assert!(same.get("note").is_none(), "{same}");
    assert!((area(&mut s) - saved).abs() < 1e-6 * saved, "edited without a change: {}", area(&mut s));
    let mut named = params("Skin");
    named["name"] = json!("Loft");
    named["stays_surface"] = json!(false);
    run(&mut s, "timeline.redefine", json!({"feature": "Loft", "command": "surface.loft", "params": named}));
    assert!((area(&mut s) - saved).abs() < 1e-6 * saved, "nor does what it is kept as: {}", area(&mut s));
    // The rails in another order are a changed input: made anew, and it says so.
    let mut turned = params("Skin");
    turned["rails"] = json!([rail("w2"), rail("w1"), rail("w3")]);
    let moved = run(&mut s, "timeline.redefine", json!({"feature": "Loft", "command": "surface.loft", "params": turned}));
    assert!(!leaning(&s), "a changed input makes it anew");
    assert!(moved["note"].as_str().is_some_and(|n| n.contains("guide rails")), "{moved}");
    assert!((area(&mut s) - flat).abs() < 1e-6 * flat, "edited, its walls are flat: {}, wanted {flat}", area(&mut s));

    // `timeline.edit` goes by the same rule: rails set as they were keep the mark, rails in another
    // order drop it and say so. Renamed, it keeps the shape too.
    run(&mut s, "doc.open", json!({"path": path}));
    run(&mut s, "timeline.rename", json!({"feature": "Loft", "name": "Old loft"}));
    run(&mut s, "timeline.rename", json!({"feature": "Old loft", "name": "Loft"}));
    let mut rails = run(&mut s, "timeline.inspect", json!({"feature": "Loft"}))["definition"]["rails"].clone();
    assert_eq!(rails.as_array().map(Vec::len), Some(3), "{rails}");
    let same = run(&mut s, "timeline.edit", json!({"feature": "Loft", "set": {"rails": rails}}));
    assert!(leaning(&s) && same.get("note").is_none(), "{same}");
    assert!((area(&mut s) - saved).abs() < 1e-6 * saved, "the same rails set: {}", area(&mut s));
    rails.as_array_mut().unwrap().swap(0, 1);
    let moved = run(&mut s, "timeline.edit", json!({"feature": "Loft", "set": {"rails": rails}}));
    assert!(!leaning(&s), "changed rails make it anew");
    assert!(moved["note"].as_str().is_some_and(|n| n.contains("guide rails")), "{moved}");
    assert!((area(&mut s) - flat).abs() < 1e-6 * flat, "its rails changed, its walls are flat: {}, wanted {flat}", area(&mut s));
}

/// Draws `rails` on XZ, each a chain of lines through its (x, z) points, and lofts `sections` along
/// them: the refusal, `None` when the loft builds.
fn refusal(s: &mut Session, sections: &Value, rails: &[Vec<[f64; 2]>]) -> Option<String> {
    let mut chains = Vec::new();
    for (k, points) in rails.iter().enumerate() {
        let name = format!("Guide{k}");
        run(s, "sketch.create", json!({"plane": "XZ", "name": name}));
        let points: Vec<[f64; 2]> = points.iter().map(|[x, z]| [*x, -z]).collect();
        let ids: Vec<String> = (1..points.len()).map(|i| format!("g{i}")).collect();
        run(s, "sketch.line", json!({"points": points, "ids": ids}));
        run(s, "sketch.finish", json!({}));
        chains.push(json!({"sketch": name, "curves": ids}));
    }
    s.execute("solid.loft", &json!({"sections": sections, "rails": chains, "operation": "new"})).err().map(|e| e.to_string())
}

/// A rail that misses a section of a loft closing at a point names the section by its number as
/// picked, also when the point is picked first (#36713): the loft then runs through the sections
/// last picked first, and of four circles the first picked, section 2, was called section 4. With
/// one circle, that is the profile, and the point is the point. Circles of radius 10 every 20 up
/// from z = 0, the point 20 past the last, and a rail up their edges but 2 mm off one, 3 mm off the
/// point, or ending 5 mm short of it.
#[test]
fn a_rail_of_a_loft_from_a_point_names_the_section_it_misses_as_picked() {
    for count in [1usize, 2, 4] {
        for point_first in [true, false] {
            let tip = 20.0 * count as f64;
            let session = || {
                let mut s = crate::session();
                for (name, z) in (0..count).map(|k| (format!("C{k}"), 20.0 * k as f64)).chain([("Tip".to_string(), tip)]) {
                    run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
                    if name == "Tip" {
                        run(&mut s, "sketch.point", json!({"point": [0, 0], "id": "apex"}));
                    } else {
                        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}));
                    }
                    run(&mut s, "sketch.finish", json!({}));
                }
                s
            };
            let mut sections: Vec<Value> = (0..count).map(|k| json!({"sketch": format!("C{k}")})).collect();
            sections.push(json!({"sketch": "Tip", "point": "apex"}));
            if point_first {
                sections.reverse();
            }
            let sections = Value::Array(sections);
            // Up the edges at x = `side` · 10, 2 mm farther out at circle `miss`, on to `end`.
            let rail = |side: f64, miss: Option<usize>, end: [f64; 2]| -> Vec<[f64; 2]> {
                let edge = |k: usize| [side * if miss == Some(k) { 12.0 } else { 10.0 }, 20.0 * k as f64];
                (0..count).map(edge).chain([end]).collect()
            };
            let what = format!("{count} circles, point first {point_first}");
            let fits = rail(1.0, None, [0.0, tip]);
            assert_eq!(refusal(&mut session(), &sections, std::slice::from_ref(&fits)), None, "{what}");
            for miss in 0..count {
                let picked = if point_first { count + 1 - miss } else { miss + 1 };
                let section = if count == 1 { "the profile".to_string() } else { format!("section {picked}") };
                let off = rail(1.0, Some(miss), [0.0, tip]);
                let e = refusal(&mut session(), &sections, std::slice::from_ref(&off)).unwrap();
                assert!(e.contains(&format!("guide rail 1 crosses {section}'s plane 2.000 mm")), "{what}, circle {miss}: {e}");
                let e = refusal(&mut session(), &sections, &[rail(-1.0, None, [0.0, tip]), off]).unwrap();
                assert!(e.contains(&format!("guide rail 2 crosses {section}'s plane 2.000 mm")), "{what}, circle {miss}: {e}");
            }
            let e = refusal(&mut session(), &sections, &[rail(1.0, None, [2.5, tip - 5.0])]).unwrap();
            assert!(e.contains("guide rail 1 does not reach the point"), "{what}: {e}");
            let e = refusal(&mut session(), &sections, &[rail(1.0, None, [3.0, tip])]).unwrap();
            assert!(e.contains("guide rail 1 passes the point 3.000 mm away"), "{what}: {e}");
        }
    }
}

/// A rail that turns back between two sections names them as picked too (#36713). Circles of
/// radius 10 on planes turned 0, 40 and 60 deg about one line, their middles 20 from it, and a rail
/// that swings out past that line and back between the first two before it runs on up the edges.
/// Picked that way round they are lofted last first, and the message named the other two.
#[test]
fn a_rail_that_turns_back_names_the_sections_as_picked() {
    // The point `far` from the line x = 20, z = 0 on the plane turned `deg` about it.
    let on = |deg: f64, far: f64| {
        let (sin, cos) = deg.to_radians().det_sin_cos();
        [20.0 - far * cos, -far * sin]
    };
    let rail = vec![on(0.0, 10.0), [30.0, 4.0], [30.0, -6.0], on(40.0, 10.0), on(60.0, 10.0)];
    for (picked, named) in [([0.0f64, 40.0, 60.0], "section 1 and section 2"), ([60.0, 40.0, 0.0], "section 2 and section 3")] {
        let mut s = crate::session();
        for (k, deg) in picked.iter().enumerate() {
            let ([x, z], (sin, cos)) = (on(*deg, 20.0), deg.to_radians().det_sin_cos());
            let plane = json!({"origin": [x, 0, z], "x_dir": [cos, 0, sin], "y_dir": [0, 1, 0]});
            run(&mut s, "sketch.create", json!({"name": format!("C{k}"), "plane": plane}));
            run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}));
            run(&mut s, "sketch.finish", json!({}));
        }
        let sections = json!([{"sketch": "C0"}, {"sketch": "C1"}, {"sketch": "C2"}]);
        let e = refusal(&mut s, &sections, std::slice::from_ref(&rail)).unwrap();
        assert!(e.contains(&format!("guide rail 1 turns back between {named}:")), "{picked:?}: {e}");
    }
}

/// An L slid along its own first leg in a surface loft (#32998): `A` and `B`, 10 apart, on the XY
/// plane, `Off0.01` and `Off0.0001` like `B` that far beside the line, `A3` and `B3` the first two
/// drawn in 3D sketches, `Up` one lifted 5 past `B`, `Turned` the first turned about its leg, here
/// 5 long, its end from (10, 10, 0) to (10, 8, 6), and `R`, the straight rails through the ends of
/// `A` and `B` and from that end of `A` to `Turned`'s.
fn slid_sketches(s: &mut Session) {
    let ell = |x: f64| json!([[x, 0], [x + 10.0, 0], [x + 10.0, 10]]);
    let turned = json!([[5, 0], [10, 0], [10, 10]]);
    for (name, points, z, y_dir) in [
        ("A", ell(0.0), 0, [0.0, 1.0, 0.0]),
        ("B", ell(10.0), 0, [0.0, 1.0, 0.0]),
        ("Up", ell(20.0), 5, [0.0, 1.0, 0.0]),
        ("Turned", turned, 0, [0.0, 0.8, 0.6]),
        ("Off0.01", json!([[10, 0.01], [20, 0.01], [20, 10.01]]), 0, [0.0, 1.0, 0.0]),
        ("Off0.0001", json!([[10, 0.0001], [20, 0.0001], [20, 10.0001]]), 0, [0.0, 1.0, 0.0]),
    ] {
        run(s, "sketch.create", json!({"name": name, "plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": y_dir}}));
        run(s, "sketch.line", json!({"points": points, "infer": false}));
        run(s, "sketch.finish", json!({}));
    }
    for (name, x) in [("A3", 0.0), ("B3", 10.0)] {
        run(s, "sketch.create3d", json!({"name": name}));
        run(s, "sketch.line3d", json!({"points": [[x, 0, 0], [x + 10.0, 0, 0], [x + 10.0, 10, 0]]}));
        run(s, "sketch.finish", json!({}));
    }
    run(s, "sketch.create3d", json!({"name": "R"}));
    run(s, "sketch.line3d", json!({"points": [[0, 0, 0], [10, 0, 0]]}));
    run(s, "sketch.line3d", json!({"points": [[10, 10, 0], [20, 10, 0]]}));
    run(s, "sketch.line3d", json!({"points": [[10, 10, 0], [10, 8, 6]]}));
    run(s, "sketch.finish", json!({}));
}

/// The strip between the two copies of the leg an L slides along is a line, so the loft is the
/// strip between the other legs alone, 10 by 10: on sketch planes, and in 3D sketches along one
/// rail and along both (it failed with "status 1001"). Turned about that leg instead, the L leaves
/// the triangle its other leg goes through, ½ · 10 · 6, with a rail or none. The square's face
/// carries the name it has in the loft that slides 0.01 beside the line, where the other strip is
/// there too. The design saved and opened again is the same, and `timeline.redefine` and
/// `timeline.edit` make it too.
#[test]
fn a_surface_loft_whose_section_slides_along_its_own_line_leaves_that_strip_out() {
    let mut s = crate::session();
    slid_sketches(&mut s);
    let flat = |n: &str| json!({"sketch": n, "curves": ["l1", "l2"]});
    let space = |n: &str| json!({"sketch": n, "curves": ["w1", "w2"]});
    let rail = |c: &str| json!({"sketch": "R", "curves": [c]});
    let (planar, drawn) = (json!([flat("A"), flat("B")]), json!([space("A3"), space("B3")]));
    let cases = [
        ("Planar", &planar, None),
        ("SpaceOne", &drawn, Some(json!([rail("w1")]))),
        ("SpaceOther", &drawn, Some(json!([rail("w2")]))),
        ("SpaceBoth", &drawn, Some(json!([rail("w1"), rail("w2")]))),
    ];
    let square = |s: &Session, body: &str| {
        let m = measure(s, body);
        assert!((m.area - 100.0).abs() < 1e-7, "{body}: {}", m.area);
        assert!((m.bbox.min.x - 10.0).abs() < 1e-6 && (m.bbox.max.x - 20.0).abs() < 1e-6, "{body}: {:?}", m.bbox);
    };
    for (body, sections, rails) in &cases {
        let mut p = json!({"sections": sections, "name": body, "body_name": body});
        if let Some(rails) = rails {
            p["rails"] = rails.clone();
        }
        let reply = run(&mut s, "surface.loft", p);
        assert!(reply["warning"].is_null(), "{body}: {reply}");
        square(&s, body);
        assert_eq!(face_names(&mut s, body).len(), 1, "{body}");
    }
    let turned = json!([flat("A"), flat("Turned")]);
    run(&mut s, "surface.loft", json!({"sections": turned, "body_name": "Fan"}));
    run(&mut s, "surface.loft", json!({"sections": turned, "rails": [rail("w3")], "body_name": "FanRail"}));
    let doc = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    let reopened = crate::session_new(doc);
    for (body, ..) in &cases {
        square(&reopened, body);
    }
    for body in ["Fan", "FanRail"] {
        for s in [&s, &reopened] {
            assert!((measure(s, body).area - 30.0).abs() < 1e-7, "{body}: {}", measure(s, body).area);
        }
    }

    // Beside the line: both strips, 10 by 10 and 10 by the offset (to 1e-6 of the area).
    for off in [0.01, 0.0001] {
        let name = format!("Off{off}");
        run(&mut s, "surface.loft", json!({"sections": [flat("A"), flat(&name)], "body_name": format!("By{off}")}));
        let area = measure(&s, &format!("By{off}")).area;
        assert!((area - (100.0 + 10.0 * off)).abs() < 1e-6 * area, "{off} beside the line: {area}");
        let (both, one) = (face_names(&mut s, &format!("By{off}")), face_names(&mut s, "Planar"));
        assert!(both.len() == 2 && both.contains(&one[0]), "{both:?} and {one:?}");
        // Redefined onto the line and back.
        for (to, want) in [("B", 100.0), (name.as_str(), area)] {
            let p = json!({"sections": [flat("A"), flat(to)], "body_name": "Planar"});
            run(&mut s, "timeline.redefine", json!({"feature": "Planar", "command": "surface.loft", "params": p}));
            let got = measure(&s, "Planar").area;
            assert!((got - want).abs() < 1e-7, "redefined to {to}: {got}");
        }
        let p = json!({"sections": [flat("A"), flat("B")], "body_name": "Planar"});
        run(&mut s, "timeline.redefine", json!({"feature": "Planar", "command": "surface.loft", "params": p}));
    }
    run(&mut s, "timeline.edit", json!({"feature": "SpaceBoth", "set": {"rail_fit": "stretch"}}));
    square(&s, "SpaceBoth");
}

/// Three sections of which the first two slide along a leg and the third lies off its line: the
/// skin bends off the line there, so both strips have an area and a face, as they had. Two sections
/// on one straight line leave no strip at all, and the loft says so instead of "status 1001";
/// nothing is added.
#[test]
fn a_surface_loft_with_no_strip_left_says_so() {
    let mut s = crate::session();
    slid_sketches(&mut s);
    let flat = |n: &str, curves: &[&str]| json!({"sketch": n, "curves": curves});
    let ell = ["l1", "l2"];
    run(&mut s, "surface.loft", json!({"sections": [flat("A", &ell), flat("B", &ell), flat("Up", &ell)], "body_name": "Three"}));
    assert_eq!(face_names(&mut s, "Three").len(), 2);
    let before = s.doc.features.len();
    let line = json!({"sections": [flat("A", &["l1"]), flat("B", &["l1"])]});
    let said = s.execute("surface.loft", &line).unwrap_err().to_string();
    assert!(said.contains("the loft has no area") && said.contains("move or turn a section") && !said.contains("1001"), "{said}");
    assert_eq!(s.doc.features.len(), before, "nothing was added");
}
