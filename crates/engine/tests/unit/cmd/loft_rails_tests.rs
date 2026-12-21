//! Guide rails through the loft commands (#201): solid.loft and surface.loft with a rail,
//! scaling or stretching, checked against analytic values; editing, naming, saving and hostile
//! values.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cad_geom::det::DetMath;
use std::f64::consts::PI;

use serde_json::Value;
use solidcraft_derive::json;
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
    let seventeen: Vec<String> = ids.iter().cycle().take(17).cloned().collect();
    assert!(s.execute("timeline.edit", &json!({"feature": "Railed", "set": {"rails": stored(&seventeen)}})).is_err());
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
        run(
            &mut s,
            "surface.loft",
            json!({
                "sections": [{"body": "Support", "edges": [[5, 0, 10]]}, {"sketch": "Middle", "curves": ["section"]}, {"body": "FarSupport", "edges": [[5, 0, 40]]}],
                "rails": [{"sketch": "Guide", "curves": ["rail"]}],
                "continuity": [order, order],
                "crown": [-0.5, 0.0],
                "body_name": name
            }),
        );
        let area = measure(&s, name).area;
        assert!((area - 300.0).abs() < 1e-4, "{order}: {area}");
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

/// A loft between two meridian arcs along a quarter-cylinder wall's top edge (an edge guide) and
/// a ring rail above it. The wall is radius 20 about Z, z from 0 to 10, from the X to the Y axis;
/// each meridian (in the planes y = 0 and x = 0) is a quarter circle of radius 5 about (15, 10)
/// in (radius, z), from the wall's edge at (20, 10), leaving straight up, along the wall, to the
/// ring of radius 15 at z = 15. The loft passes through the guide. At G1 it leaves the wall
/// tangent to it all along the guide: its normal is the wall's, the radial direction. At G0 the
/// same network has no condition there, and its blend across the guide is the Coons patch's:
/// halfway along the guide its radial step is the 5 mm between the rings less the chords' share,
/// 5 (1 - cos 45°) = 1.46 mm towards the axis, against the meridians' 5π/2 = 7.85 mm rise, so the
/// surface leans off the wall there by roughly atan(1.46 / 7.85) = 10.6° (the fit moves it a
/// little). The check asks for more than 5°, so it measures the continuity, not the inputs.
#[test]
fn an_edge_guide_holds_its_continuity_with_the_face_it_bounds_between_the_sections() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"name": "Floor", "plane": "XY"}));
    let h = 20.0 * std::f64::consts::FRAC_1_SQRT_2;
    run(&mut s, "sketch.arc.three_point", json!({"start": [20, 0], "end": [0, 20], "through": [h, h], "id": "rim"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Floor", "curves": ["rim"], "distance": 10, "body_name": "Wall"}));
    run(&mut s, "sketch.create", json!({"name": "Top", "plane": {"origin": [0, 0, 15], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    let r = 15.0 * std::f64::consts::FRAC_1_SQRT_2;
    run(&mut s, "sketch.arc.three_point", json!({"start": [15, 0], "end": [0, 15], "through": [r, r], "id": "ring"}));
    run(&mut s, "sketch.finish", json!({}));
    let m = 5.0 * std::f64::consts::FRAC_1_SQRT_2;
    for (name, x_dir) in [("MeridianX", [1, 0, 0]), ("MeridianY", [0, 1, 0])] {
        run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": [0, 0, 0], "x_dir": x_dir, "y_dir": [0, 0, 1]}}));
        run(&mut s, "sketch.arc.three_point", json!({"start": [20, 10], "end": [15, 15], "through": [15.0 + m, 10.0 + m], "id": "m"}));
        run(&mut s, "sketch.finish", json!({}));
    }
    let lean = |s: &mut Session, name: &str, order: &str| -> f64 {
        run(
            s,
            "surface.loft",
            json!({
                "sections": [{"sketch": "MeridianX", "curves": ["m"]}, {"sketch": "MeridianY", "curves": ["m"]}],
                "rails": [{"sketch": "Top", "curves": ["ring"]}],
                "edge_guides": [{"body": "Wall", "edges": [[10.0 * 3f64.sqrt(), 10.0, 10.0]], "continuity": order}],
                "body_name": name
            }),
        );
        let world = s.world_state().unwrap();
        let body = &world.body(name).unwrap().body;
        let mut worst: f64 = 0.0;
        for k in 1..10 {
            let a = (9.0 * k as f64).to_radians();
            let p = cad_values::Vec3::new(20.0 * a.det_cos(), 20.0 * a.det_sin(), 10.0);
            let on = body.closest_to_point(&[0], &[], [p.x, p.y, p.z]).unwrap().unwrap();
            assert!(on.distance < 1e-3, "{order}: the loft misses the guide at {}° by {}", 9 * k, on.distance);
            // The normal where the guide point lands on the face (the fitted face is within its
            // tolerance of the guide, not on it exactly).
            let n = body.face_normal_at(0, cad_values::Vec3::from(on.to)).unwrap().unwrap();
            let radial = cad_values::Vec3::new(a.det_cos(), a.det_sin(), 0.0);
            worst = worst.max(n.normalized().unwrap().dot(radial).abs().min(1.0).det_acos());
        }
        worst
    };
    let tangent = lean(&mut s, "Tangent", "g1");
    assert!(tangent < 1e-3, "at G1 the loft leans off the wall by {tangent} rad");
    let plain = lean(&mut s, "Plain", "g0");
    assert!(plain > 5f64.to_radians(), "at G0 the loft should lean off the wall by about 10.6°, not {}°", plain.to_degrees());
}

/// Each edge guide says whether the loft stops at it. Two straight sections along X from x = 0
/// to 20, at y = 0 and y = 10 in the plane z = 0, cross a shelf's open edge (the shelf is the
/// sheet x from -10 to 5, y from 0 to 10, z = 0; its edge the line x = 5) and a sketch rail at
/// x = 15. The loft is flat, so its area is its length along X times 10:
/// - stopping at the edge guide cuts both sections at x = 5, and the rail, which never stops it,
///   lets it run on through the sections' far ends: x from 5 to 20, area 150;
/// - running past the edge guide keeps the sections whole: x from 0 to 20, area 200;
/// - with the edge guide alone, stopping keeps the longer part of each section (15 of 20 mm),
///   area 150, and running past crosses it inside the loft, area 200.
///
/// G1 with the shelf where the loft stops at its edge: the sections lie in the shelf's plane,
/// so they leave it tangent, and the loft is the same 150 mm² rectangle.
#[test]
fn an_edge_guide_stops_the_loft_or_lets_it_run_past() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"name": "ShelfSide", "plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, -1]}}));
    run(&mut s, "sketch.line", json!({"points": [[-10, 0], [5, 0]], "ids": ["side"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "ShelfSide", "curves": ["side"], "distance": 10, "body_name": "Shelf"}));
    for (name, y) in [("Near", 0), ("Far", 10)] {
        run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": [0, y, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0]], "ids": ["section"]}));
        run(&mut s, "sketch.finish", json!({}));
    }
    run(&mut s, "sketch.create", json!({"name": "RailSketch", "plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[15, 0], [15, 10]], "ids": ["rail"]}));
    run(&mut s, "sketch.finish", json!({}));
    let sections = json!([{"sketch": "Near", "curves": ["section"]}, {"sketch": "Far", "curves": ["section"]}]);
    let area = |s: &mut Session, name: &str, rail: bool, order: &str, relimit: bool| -> f64 {
        let mut p = json!({
            "sections": sections.clone(),
            "edge_guides": [{"body": "Shelf", "edges": [[5, 5, 0]], "continuity": order, "relimit": relimit}],
            "body_name": name
        });
        if rail {
            p["rails"] = json!([{"sketch": "RailSketch", "curves": ["rail"]}]);
        }
        run(s, "surface.loft", p);
        measure(s, name).area
    };
    for (name, rail, order, relimit, expected) in [
        ("Stopped", true, "g0", true, 150.0),
        ("RunOn", true, "g0", false, 200.0),
        ("AloneStopped", false, "g0", true, 150.0),
        ("AloneRunOn", false, "g0", false, 200.0),
        ("TangentStopped", true, "g1", true, 150.0),
    ] {
        let got = area(&mut s, name, rail, order, relimit);
        assert!((got - expected).abs() < 1e-3 * expected, "{name}: area {got}, expected {expected}");
    }
    let world = s.world_state().unwrap();
    let tangent = &world.body("TangentStopped").unwrap().body;
    for y in [1.0, 5.0, 9.0] {
        let n = tangent.face_normal_at(0, cad_values::Vec3::new(5.0, y, 0.0)).unwrap().unwrap().normalized().unwrap();
        assert!(n.z.abs() > 1.0 - 1e-9, "the loft leaves the shelf along it at y = {y}: normal {n:?}");
    }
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
