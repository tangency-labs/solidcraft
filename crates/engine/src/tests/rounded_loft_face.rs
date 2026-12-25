//! A sketch on an end face of a loft whose side edges are rounded (#8284). The rounds' fitted edges
//! end a few 1e-5 mm short of the face's other edges, and where a round dies away at a corner the
//! mesh keeps an edge from a point to itself; the face's outline still closes into one profile.

use solidcraft_derive::json;
use solidcraft_kernel::api::record::Vec3;

use super::*;

/// A 40 mm square at z = 0 lofted to a circle of radius 25 at z = 40, its four side edges rounded.
fn rounded_loft(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": "XY", "name": "Square"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [-20, -20], "p1": [20, 20]}));
    run(s, "sketch.finish", json!({}));
    run(s, "sketch.create", json!({"plane": "XY", "offset": 40, "name": "Circle"}));
    run(s, "sketch.circle.center", json!({"center": [0, 0], "radius": 25}));
    run(s, "sketch.finish", json!({}));
    let section = |name: &str| json!({"sketch": name, "profiles": [{"point": [0, 0]}]});
    run(s, "solid.loft", json!({"sections": [section("Square"), section("Circle")], "operation": "new", "body_name": "Loft"}));
    // Each side edge runs from a corner of the square to the circle; pick it halfway up.
    let mid = (20.0 + 25.0 * std::f64::consts::FRAC_1_SQRT_2) / 2.0;
    let edges: Vec<Value> = [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)].iter().map(|(x, y)| json!([x * mid, y * mid, 20])).collect();
    run(s, "solid.fillet", json!({"edges": edges, "radius": 3}));
}

#[test]
fn a_sketch_on_either_end_of_a_rounded_loft_takes_the_whole_face() {
    let mut s = Session::default();
    rounded_loft(&mut s);
    for up in [-1.0, 1.0] {
        let world = s.world_state().unwrap();
        let loft = world.body("Loft").unwrap();
        let face = loft.body.faces(0.01).unwrap().into_iter().find(|f| f.plane_normal.is_some_and(|n| n.dot(Vec3::Z * up) > 0.999)).unwrap();
        let pick = json!({"body": "Loft", "index": face.index, "face": [face.centroid.x, face.centroid.y, face.centroid.z]});
        let id = run(&mut s, "sketch.create", json!({"plane": pick}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.finish", json!({}));
        let mut s2 = Session::new((*s.doc).clone());
        run(&mut s2, "solid.extrude", json!({"sketch": id, "distance": 5, "operation": "new", "body_name": "Pad"}));
        let state = s2.model.state();
        let pad = state.bodies.iter().find(|b| b.name == "Pad").unwrap();
        let v = pad.body.mesh(&crate::kernel::MeshTolerance::chord(1e-2)).unwrap().measure().volume;
        // The projected outline fits the round with splines, so it is close to the face, not exact.
        assert!(rel(v, face.area * 5.0) < 1e-2, "end {up}: {v} vs {}", face.area * 5.0);
    }
}

/// #17016: a 1 mm round at the foot of a cylinder joined to the report's loft through six cyclic
/// C2 fit splines. Replaying the commands keeps the actual spline solve, loft and geometry pick
/// in scope. The loft's wall used to be twelve faces, one per span, meeting in creases, and the
/// round crossed two of their joints; each spline is now one curve for the loft (#17014), so the
/// wall is one face: 1 wall, 2 caps, the cylinder's side and its top are 5 faces (16 before:
/// twelve walls in place of one). A round crossing joints between narrow wall faces is no longer
/// tested here: this loft has none.
#[test]
fn a_cylinder_foot_round_on_the_reported_six_section_loft_builds() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"YZ","offset":-50,"name":"Sec0"}));
    run(
        &mut s,
        "sketch.spline.fit_point",
        json!({"points":[[2.070552,15.170371],[5.656854,16.464466],[7.727407,18.705905],[7.727407,21.294095],[5.656854,23.535534],[2.070552,24.829629],[-2.070552,24.829629],[-5.656854,23.535534],[-7.727407,21.294095],[-7.727407,18.705905],[-5.656854,16.464466],[-2.070552,15.170371]],"periodic":true}),
    );
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane":"YZ","offset":-30,"name":"Sec1"}));
    run(
        &mut s,
        "sketch.spline.fit_point",
        json!({"points":[[4.753197,10.144903],[13.641449,12.421417],[17.739175,17.359335],[17.739175,22.640665],[13.641449,27.578583],[4.753197,29.855097],[-4.753197,29.855097],[-13.641449,27.578583],[-17.739175,22.640665],[-17.739175,17.359335],[-13.641449,12.421417],[-4.753197,10.144903]],"periodic":true}),
    );
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane":"YZ","offset":-10,"name":"Sec2"}));
    run(
        &mut s,
        "sketch.spline.fit_point",
        json!({"points":[[6.390064,6.088642],[19.048813,8.888193],[23.848042,16.272463],[23.848042,23.727537],[19.048813,31.111807],[6.390064,33.911358],[-6.390064,33.911358],[-19.048813,31.111807],[-23.848042,23.727537],[-23.848042,16.272463],[-19.048813,8.888193],[-6.390064,6.088642]],"periodic":true}),
    );
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane":"YZ","offset":10,"name":"Sec3"}));
    run(
        &mut s,
        "sketch.spline.fit_point",
        json!({"points":[[6.537189,5.361726],[18.243501,9.053899],[24.397123,16.077686],[24.397123,23.922314],[18.243501,30.946101],[6.537189,34.638274],[-6.537189,34.638274],[-18.243501,30.946101],[-24.397123,23.922314],[-24.397123,16.077686],[-18.243501,9.053899],[-6.537189,5.361726]],"periodic":true}),
    );
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane":"YZ","offset":30,"name":"Sec4"}));
    run(
        &mut s,
        "sketch.spline.fit_point",
        json!({"points":[[5.311867,9.096713],[15.614184,11.412199],[19.824158,17.078473],[19.824158,22.921527],[15.614184,28.587801],[5.311867,30.903287],[-5.311867,30.903287],[-15.614184,28.587801],[-19.824158,22.921527],[-19.824158,17.078473],[-15.614184,11.412199],[-5.311867,9.096713]],"periodic":true}),
    );
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane":"YZ","offset":50,"name":"Sec5"}));
    run(
        &mut s,
        "sketch.spline.fit_point",
        json!({"points":[[2.329371,14.204445],[6.363961,15.757359],[8.693332,18.447086],[8.693332,21.552914],[6.363961,24.242641],[2.329371,25.795555],[-2.329371,25.795555],[-6.363961,24.242641],[-8.693332,21.552914],[-8.693332,18.447086],[-6.363961,15.757359],[-2.329371,14.204445]],"periodic":true}),
    );
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.loft",
        json!({"sections":[{"sketch":"Sec0"},{"sketch":"Sec1"},{"sketch":"Sec2"},{"sketch":"Sec3"},{"sketch":"Sec4"},{"sketch":"Sec5"}],"name":"Loft1","body_name":"LoftBody","operation":"new"}),
    );
    run(&mut s, "solid.cylinder", json!({"base":[0,0,25],"axis":[0,0,1],"radius":6,"height":14,"operation":"join","targets":["LoftBody"]}));
    let before = volume(&mut s);
    let state = s.model.state();
    let body = &state.body("LoftBody").unwrap().body;
    assert!(body.validity().is_empty(), "{:?}", body.validity());
    assert_eq!(body.face_count(), 5, "one loft wall, two caps, the cylinder's side and top");
    drop(state);
    run(&mut s, "solid.fillet", json!({"edges": [[6, 0, 33]], "radius": 1, "name": "Foot", "body": "LoftBody"}));
    let state = s.model.state();
    assert_eq!(state.bodies.len(), 1);
    let body = &state.body("LoftBody").unwrap().body;
    assert!(body.validity().is_empty(), "{:?}", body.validity());
    assert!(body.face_count() > 5, "the round must add its own faces");
    // A concave foot round fills the gap between its two supports.
    assert!(volume(&mut s) > before);
    let bytes = crate::io::write_design_container(&s.doc).unwrap();
    let reopened = Session::new(crate::io::read_design(&bytes).unwrap());
    let state = reopened.model.state();
    let body = &state.body("LoftBody").unwrap().body;
    assert!(body.validity().is_empty(), "{:?}", body.validity());
}

#[test]
fn cylinder_top_to_offset_circle_adds_frustum_volume() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius":10,"height":10,"body_name":"Cylinder"}));
    let sketch = run(&mut s, "sketch.create", json!({"plane":"XY","offset":30}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.circle.center", json!({"center":[0,0],"radius":5}));
    run(&mut s, "sketch.finish", json!({}));
    let before = volume(&mut s);
    run(&mut s, "solid.loft", json!({"sections":[{"body":"Cylinder","face":[0,0,10]},{"sketch":sketch,"profiles":[0]}],"operation":"join"}));
    // Integrating pi*(R + (r-R)*z/h)^2 from 0 to h gives
    // pi*h*(R² + R*r + r²)/3; R=10, r=5, h=20 mm.
    let expected = std::f64::consts::PI * 20.0 * (100.0 + 50.0 + 25.0) / 3.0;
    let added = volume(&mut s) - before;
    assert!(rel(added, expected) < 1e-3, "{added} vs {expected}");
}

/// #40184: an oval 12 high, a loft from it down to a circle of radius 10, shelled 3 thick with the
/// loft's sides and bottom open, so the wall ends below on the loft's side faces, and a stem of
/// radius 11 from below up to the inside of the top. The stem meets the long inner walls (radius
/// 61, about y = 52.307 and y = -52.307) in four upright edges, one of them at
/// [`STEM_EDGE`] and the others its mirror images in x and in y.
fn stem_in_a_shell_over_a_loft() -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "C", "offset": "-12.0"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10.0}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "O", "offset": "0"}));
    run(
        &mut s,
        "sketch.arc.center_point",
        json!({"center": [20.0, 0], "start": [22.857142857142858, -7.472398188926869], "end": [22.857142857142858, 7.472398188926869], "id": "r"}),
    );
    run(
        &mut s,
        "sketch.arc.center_point",
        json!({"center": [0, -52.306787322488084], "start": [22.857142857142858, 7.472398188926869], "end": [-22.857142857142858, 7.472398188926869], "id": "t"}),
    );
    run(
        &mut s,
        "sketch.arc.center_point",
        json!({"center": [-20.0, 0], "start": [-22.857142857142858, 7.472398188926869], "end": [-22.857142857142858, -7.472398188926869], "id": "l"}),
    );
    run(
        &mut s,
        "sketch.arc.center_point",
        json!({"center": [0, 52.306787322488084], "start": [-22.857142857142858, -7.472398188926869], "end": [22.857142857142858, -7.472398188926869], "id": "b"}),
    );
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "O", "distance": 12.0, "operation": "new", "name": "E"}));
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "C"}, {"sketch": "O"}], "operation": "join", "name": "L"}));
    run(
        &mut s,
        "solid.shell",
        json!({"body": "Body1", "faces": [[1.0, 1.0, -12.0], [0, 10.846606338755958, -6.0], [0, -10.846606338755958, -6.0], [19.0, 0, -6.0], [-19.0, 0, -6.0]], "tangent_chain": true, "thickness": "3.0"}),
    );
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S", "offset": "-16.0"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 11.0}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 26.5, "operation": "join", "name": "Stem"}));
    s
}

/// One upright edge between the stem and an inner wall.
const STEM_EDGE: (f64, f64) = (7.2656364954634585, -8.258966419340224);

/// The part without rounds, as 0.72.0 measures it, and what one round of 0.45, 0.505 and 1 adds:
/// the region between the stem's circle, the wall's and the ball's, each point of it filled
/// from the loft's side face up to the inside of the top at z = 9. That face is ruled between the
/// circle's and the oval's splines; the region was integrated over it by Gauss points, apart from
/// the kernel. For 0.45 and 0.5, which 0.72.0 rounds, the integral agrees with it to 4e-6 mm³.
const STEM_PLAIN: f64 = 16435.38506;
const STEM_FILLS: [(f64, f64); 3] = [(0.45, 6.254314), (0.505, 7.725164), (1.0, 25.905577)];

/// A round of one of those edges runs out below on the loft's side face. To close its end the
/// kernel continued that face by 7.5 times the radius, which from 0.505 on put a crease
/// into it that the validity check does not pass, and the round was refused. It is then built with
/// the face continued only as far as needed. 0.45 built before and builds the same.
#[test]
fn an_upright_round_runs_out_onto_a_lofts_side_face() {
    let (x, y) = STEM_EDGE;
    for (radius, fill) in STEM_FILLS {
        let mut s = stem_in_a_shell_over_a_loft();
        let plain = volume(&mut s);
        assert!((plain - STEM_PLAIN).abs() < 1e-4, "{plain}");
        run(&mut s, "solid.fillet", json!({"edges": [[x, y, 1]], "radius": radius}));
        let got = volume(&mut s) - plain;
        assert!((got - fill).abs() < 1e-4, "radius {radius}: added {got}, not {fill}");
    }
}

/// All four edges at once: the part is its own mirror image in x and in y, so four times the fill.
#[test]
fn four_upright_rounds_run_out_onto_a_lofts_side_faces() {
    let (x, y) = STEM_EDGE;
    let mut s = stem_in_a_shell_over_a_loft();
    let plain = volume(&mut s);
    run(&mut s, "solid.fillet", json!({"edges": [[x, y, 1], [-x, y, 1], [x, -y, 1], [-x, -y, 1]], "radius": 1}));
    let got = volume(&mut s) - plain;
    let [.., (_, fill)] = STEM_FILLS;
    assert!((got - 4.0 * fill).abs() < 4e-4, "added {got}, not four times {fill}");
}

/// `fillet-onto-loft-side-reduced-0.72.0.sc` was saved by the SolidCraft 0.72.0 release CLI
/// (`file.save`, without a preview): the part above with one edge rounded 1 and the option to
/// reduce a radius that does not fit. 0.72.0 refused 1 and reduced it to 0.502: 16443.0267 mm³.
/// This build rounds it 1 (the blend family's pending result version,
/// `blend-end-on-a-free-form-face-left-open.txt`). Opened, the design is shown as saved; the rebuild
/// says it came out differently and keeps it, and Undo shows it rebuilt.
#[test]
fn a_reduced_round_onto_a_lofts_side_saved_by_0_72_0_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-onto-loft-side-reduced-0.72.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let saved = volume(&mut opened);
    assert!((saved - 16443.0267).abs() < 1e-4, "shown as 0.72.0 saved it at first: {saved}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    let kept = volume(&mut opened);
    assert!((kept - saved).abs() < 1e-9, "kept as saved: {kept}");
    run(&mut opened, "edit.undo", json!({}));
    let rebuilt = volume(&mut opened);
    let [.., (_, fill)] = STEM_FILLS;
    assert!((rebuilt - STEM_PLAIN - fill).abs() < 1e-4, "rebuilt at the full radius: {rebuilt}");
}
