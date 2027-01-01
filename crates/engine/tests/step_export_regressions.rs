//! STEP export regressions found by round-tripping the robustness designs: a body the app built
//! must export, and read back as the same solid.
//! Also what a STEP or an IGES file holds beside the bodies: the curves of sketches.
#![cfg(feature = "solidcore")]

use cad_geom::det::DetMath;
use serde_json::{Value, json};
use solidcraft_engine::Session;
use solidcraft_kernel::{measure, step_export, step_import};

// Sessions with every command family installed: `crate::session()` and the like.
include!("support/session.rs");

fn run(s: &mut Session, script: Value) {
    for c in script.as_array().into_iter().flatten() {
        let (id, p) = (c["command"].as_str().unwrap_or_default(), &c["params"]);
        if let Err(e) = s.execute(id, p) {
            panic!("{id} {p}: {e}");
        }
    }
}

/// The design's one body exports, and reads back closed with the same volume and area, with no
/// notes.
fn round_trips(s: &Session) {
    let notes = round_trip_notes(s);
    assert!(notes.is_empty(), "{notes:?}");
}

/// The design's one body exports, and reads back as one closed body with the same volume and
/// area: the read-back's notes.
fn round_trip_notes(s: &Session) -> Vec<String> {
    let st = s.model.state();
    assert_eq!(st.bodies.len(), 1);
    let body = &st.bodies[0].body;
    let text = step_export(&[body], "test").unwrap_or_else(|e| panic!("export: {e}"));
    let imp = step_import(&text).unwrap_or_else(|e| panic!("import: {e}"));
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    assert!(imp.bodies[0].closed, "{:?}", imp.warnings);
    let (a, b) = (measure(body).unwrap(), measure(&imp.bodies[0].body).unwrap());
    assert!((a.volume - b.volume).abs() < 1e-3 * a.volume, "volume {} -> {}", a.volume, b.volume);
    assert!((a.area - b.area).abs() < 1e-3 * a.area, "area {} -> {}", a.area, b.area);
    imp.warnings
}

/// A cylinder of radius 10 and height 100 at x = 50, mirrored in the YZ plane, the source
/// removed: the mirrored body's two end edges are written as STEP `CIRCLE`s, as the source's are,
/// not as rational B-splines (WR-21139), and they read back as circles of radius 10 on a solid
/// of volume pi * 10^2 * 100. A reader could not get the hole's diameter from the B-spline.
#[test]
fn a_mirrored_cylinder_exports_its_circles_as_circles() {
    let mut s = crate::session();
    run(
        &mut s,
        json!([
            {"command":"solid.cylinder","params":{"radius":10,"height":100,"base":[50,0,0],"operation":"new","name":"Cyl","body_name":"Cyl"}},
            {"command":"solid.mirror","params":{"bodies":["Cyl"],"plane":"YZ","name":"Mirror"}},
            {"command":"solid.remove","params":{"bodies":["Cyl"],"name":"RemoveOriginal"}}
        ]),
    );
    round_trips(&s);
    let st = s.model.state();
    let body = &st.bodies[0].body;
    let text = step_export(&[body], "test").unwrap_or_else(|e| panic!("export: {e}"));
    assert_eq!(text.matches("=CIRCLE(").count(), 2, "{text}");
    let imp = step_import(&text).unwrap_or_else(|e| panic!("import: {e}"));
    let circles: Vec<f64> = imp.bodies[0]
        .body
        .record()
        .edges
        .iter()
        .filter_map(|e| match e.curve {
            solidcraft_kernel::api::record::brep::Curve::Circle { radius, .. } => Some(radius),
            _ => None,
        })
        .collect();
    assert_eq!(circles.len(), 2, "{circles:?}");
    assert!(circles.iter().all(|r| (r - 10.0).abs() < 1e-9), "{circles:?}");
    let want = std::f64::consts::PI * 100.0 * 100.0;
    let got = measure(&imp.bodies[0].body).unwrap().volume;
    assert!((got - want).abs() < 1e-6 * want, "volume {got}, expected {want}");
}

/// Robustness seed 19, shrunk: a three-quarter turn of a rectangle, a sphere cut, a 1 mm shell.
/// The shell moves revolved faces by a scale across their axis; export refused them and the
/// refusal surfaced as a panic ("a Display implementation returned an error").
#[test]
fn shelled_revolve_with_a_sphere_cut_exports() {
    let mut s = crate::session();
    run(
        &mut s,
        json!([
            {"command":"sketch.create","params":{"plane":"XZ"}},
            {"command":"sketch.rectangle.two_point","params":{"p0":[5.0,0],"p1":[25.0,5.0]}},
            {"command":"sketch.finish","params":{}},
            {"command":"solid.revolve","params":{"angle":"270 deg","axis":"Z"}},
            {"command":"solid.sphere","params":{"center":[-2.5,5.0,-2.5],"operation":"cut","radius":10.0}},
            {"command":"solid.shell","params":{"faces":[[-2.7554552980815448e-15,-15.0,-2.5000000000000004]],"thickness":1.0}}
        ]),
    );
    // With #32903 fixed the shell's edges lie on their faces within the tolerance the body
    // states, so the read-back has no notes (main expected one, for an edge 8.4e-5 mm off).
    round_trips(&s);
}

/// Robustness seed 24, shrunk: a three-quarter turn of a rectangle, a chamfer of two edges, a
/// 1.5 mm shell. The same refusal as seed 19's, reached through a chamfer.
#[test]
fn shelled_chamfered_revolve_exports() {
    let mut s = crate::session();
    run(
        &mut s,
        json!([
            {"command":"sketch.create","params":{"plane":"XZ"}},
            {"command":"sketch.rectangle.two_point","params":{"p0":[10.0,0],"p1":[27.5,22.5]}},
            {"command":"sketch.finish","params":{}},
            {"command":"solid.revolve","params":{"angle":"270 deg","axis":"Z"}},
            {"command":"solid.chamfer","params":{"distance":2.0,"edges":[[7.0710678118654755,7.0710678118654755,0.0],[-19.445436482630054,19.44543648263006,0.0]]}},
            {"command":"solid.shell","params":{"faces":[[18.75,0.0,-11.358616634594824]],"thickness":1.5}}
        ]),
    );
    round_trips(&s);
}

/// A STEP file's entities, read far enough to find the curves of sketches in it: the type and the
/// parameters of each by id.
struct StepFile(std::collections::BTreeMap<String, (String, Vec<String>)>);

/// A curve of a set as the file has it.
#[derive(Debug, PartialEq)]
struct FileCurve {
    name: String,
    /// The entity it is, or the one it is a trimmed part of.
    kind: String,
    /// Its length for a line or an arc, in mm.
    length: f64,
    /// Its ends, or its control points for a spline.
    points: Vec<[f64; 3]>,
}

impl StepFile {
    fn read(path: &str) -> Self {
        let text = std::fs::read_to_string(path).unwrap();
        let data = text.split_once("DATA;").unwrap().1;
        let entity = |line: &str| {
            let (id, rest) = line.trim().strip_prefix('#')?.split_once('=')?;
            let (kind, params) = rest.strip_suffix(')')?.split_once('(')?;
            Some((format!("#{}", id.trim()), (kind.trim().to_string(), split_params(params))))
        };
        StepFile(data.split(";\n").filter_map(entity).collect())
    }

    fn of_kind(&self, kind: &str) -> Vec<&Vec<String>> {
        self.0.values().filter(|(k, _)| k == kind).map(|(_, p)| p).collect()
    }

    fn params(&self, id: &str) -> &(String, Vec<String>) {
        self.0.get(id).unwrap_or_else(|| panic!("no entity {id}"))
    }

    fn point(&self, id: &str) -> [f64; 3] {
        let (kind, p) = self.params(id);
        assert_eq!(kind, "CARTESIAN_POINT");
        let xyz: Vec<f64> = list(&p[1]).iter().map(|x| x.parse().unwrap()).collect();
        [xyz[0], xyz[1], xyz[2]]
    }

    /// The origin of an `AXIS2_PLACEMENT_3D`.
    fn origin(&self, id: &str) -> [f64; 3] {
        self.point(&self.params(id).1[1])
    }

    fn curve(&self, id: &str) -> FileCurve {
        let (kind, p) = self.params(id);
        let name = p[0].trim_matches('\'').to_string();
        if kind != "TRIMMED_CURVE" {
            let points = if kind.starts_with("B_SPLINE") { list(&p[2]).iter().map(|q| self.point(q)).collect() } else { Vec::new() };
            return FileCurve { name, kind: kind.clone(), length: f64::NAN, points };
        }
        let trim = |p: &str| {
            let [at, angle] = &list(p)[..] else { panic!("{p}") };
            (self.point(at), angle.strip_prefix("PARAMETER_VALUE(").unwrap().trim_end_matches(')').parse::<f64>().unwrap())
        };
        let ((a, t0), (b, t1)) = (trim(&p[2]), trim(&p[3]));
        let (basis, q) = self.params(&p[1]);
        let length = match basis.as_str() {
            "LINE" => t1 - t0,
            "CIRCLE" => (t1 - t0).rem_euclid(std::f64::consts::TAU) * q[2].parse::<f64>().unwrap(),
            other => panic!("{other}"),
        };
        FileCurve { name, kind: basis.clone(), length, points: vec![a, b] }
    }

    /// The curve sets by name, with their curves.
    fn sets(&self) -> Vec<(String, Vec<FileCurve>)> {
        let set = |p: &Vec<String>| (p[0].trim_matches('\'').to_string(), list(&p[1]).iter().map(|id| self.curve(id)).collect());
        self.of_kind("GEOMETRIC_CURVE_SET").into_iter().map(set).collect()
    }

    /// Every place a curve set has in the design, in order: the occurrences it is under, how far
    /// they move it along X (none of them turns it), and its name.
    fn placed_sets(&self) -> Vec<(String, f64, String)> {
        let mut out = Vec::new();
        for (id, (_, set)) in self.0.iter().filter(|(_, (kind, _))| kind == "GEOMETRIC_CURVE_SET") {
            let holds = |p: &&Vec<String>| list(&p[1]).contains(id);
            let wireframes = self.0.iter().filter(|(_, (kind, _))| kind == "GEOMETRICALLY_BOUNDED_WIREFRAME_SHAPE_REPRESENTATION");
            let (wireframe, _) = wireframes.map(|(id, (_, p))| (id, p)).find(|(_, p)| holds(p)).unwrap();
            let link = self.of_kind("SHAPE_REPRESENTATION_RELATIONSHIP").into_iter().find(|p| p[3] == *wireframe).unwrap();
            let shape = self.of_kind("SHAPE_DEFINITION_REPRESENTATION").into_iter().find(|p| p[1] == link[2]).unwrap();
            let product = &self.params(&shape[0]).1[2];
            out.extend(self.places(product).into_iter().map(|(under, x)| (under, x, set[0].trim_matches('\'').to_string())));
        }
        out.sort_by(|a, b| (&a.0, &a.2).cmp(&(&b.0, &b.2)));
        out
    }

    /// The places of a product (its definition's id): the occurrences above it and their way in X.
    fn places(&self, product: &str) -> Vec<(String, f64)> {
        let mut out = Vec::new();
        for placed in self.of_kind("CONTEXT_DEPENDENT_SHAPE_REPRESENTATION") {
            let link = &self.params(&self.params(&placed[1]).1[2]).1;
            if link[4] != product {
                continue;
            }
            let (_, moved) = self.params(&placed[0]).1[0].split_once("WITH_TRANSFORMATION(").unwrap();
            let moved = &self.params(moved.split_once(')').unwrap().0).1;
            let (from, to) = (self.origin(&moved[2]), self.origin(&moved[3]));
            assert_eq!([from[1], from[2]], [to[1], to[2]]);
            for (under, x) in self.places(&link[3]) {
                out.push((format!("{under}/{}", link[0].trim_matches('\'')), x + to[0] - from[0]));
            }
        }
        if out.is_empty() { vec![(String::new(), 0.0)] } else { out }
    }
}

/// The items of a list in parentheses.
fn list(p: &str) -> Vec<String> {
    split_params(p.strip_prefix('(').unwrap().strip_suffix(')').unwrap())
}

/// Parameters at the commas outside parentheses and strings.
fn split_params(p: &str) -> Vec<String> {
    let (mut out, mut depth, mut quoted) = (vec![String::new()], 0, false);
    for c in p.chars().filter(|c| *c != '\n') {
        quoted ^= c == '\'';
        depth += i32::from(!quoted && c == '(') - i32::from(!quoted && c == ')');
        if c == ',' && depth == 0 && !quoted { out.push(String::new()) } else { out.last_mut().unwrap().push(c) }
    }
    out
}

/// The five control points of [`rim_line`]'s spline.
const RIM_CONTROL: [[f64; 3]; 5] = [[0.0, 0.0, 0.0], [10.0, 5.0, 2.0], [20.0, -5.0, 4.0], [30.0, 5.0, 6.0], [40.0, 0.0, 8.0]];

/// The 3D sketch `name` of #40200: a line of 30 mm, an arc of ⌀20 over 90° in a plane that is no
/// main plane, and a control point spline with five points.
fn rim_line(s: &mut Session, name: &str) {
    let (h, r) = (std::f64::consts::FRAC_1_SQRT_2, 10.0);
    let through = [50.0 + 0.6 * r * h, r * h, 0.8 * r * h];
    run(
        s,
        json!([
            {"command":"sketch.create3d","params":{"name": name}},
            {"command":"sketch.line3d","params":{"points":[[1,2,3],[11,22,23]]}},
            {"command":"sketch.arc3d","params":{"start":[56,0,8],"through":through,"end":[50,10,0]}},
            {"command":"sketch.spline3d.control_point","params":{"points": RIM_CONTROL}},
            {"command":"sketch.finish","params":{}}
        ]),
    );
}

/// The curves of [`rim_line`] in a file, moved by `by` in X.
fn assert_rim_line(curves: &[FileCurve], by: f64) {
    let near = |a: &[[f64; 3]], b: &[[f64; 3]]| {
        a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (0..3).all(|i| (a[i] - b[i] - if i == 0 { by } else { 0.0 }).abs() < 1e-6))
    };
    let [line, arc, spline] = curves else { panic!("{curves:?}") };
    assert_eq!((line.kind.as_str(), arc.kind.as_str(), spline.kind.as_str()), ("LINE", "CIRCLE", "B_SPLINE_CURVE_WITH_KNOTS"));
    assert!((line.length - 30.0).abs() < 1e-3 && near(&line.points, &[[1.0, 2.0, 3.0], [11.0, 22.0, 23.0]]), "{line:?}");
    assert!((arc.length - 15.708).abs() < 1e-3, "{arc:?}");
    let ends = [[56.0, 0.0, 8.0], [50.0, 10.0, 0.0]];
    assert!(near(&arc.points, &ends) || near(&arc.points, &[ends[1], ends[0]]), "{arc:?}");
    assert!(near(&spline.points, &RIM_CONTROL), "{spline:?}");
}

fn export_path(name: &str) -> String {
    std::env::temp_dir().join(format!("solidcraft-sketch-curves-{}-{name}", std::process::id())).to_string_lossy().into_owned()
}

/// #40200: a design with a 3D sketch alone exports its curves, one named set with the line, the
/// arc and the spline as they are, through either command, and the same with the sketch named.
/// Without `sketch_curves` it is still refused for having no bodies, and no file is written.
#[test]
fn a_3d_sketch_exports_its_curves_as_one_named_set() {
    let mut s = crate::session();
    rim_line(&mut s, "Rim line");
    let path = export_path("rim.step");
    let _ = std::fs::remove_file(&path);
    for off in [Value::Null, json!(false), json!([])] {
        for command in ["file.export", "file.export_step"] {
            let refused = s.execute(command, &json!({"path": path, "sketch_curves": off})).unwrap_err().to_string();
            assert!(refused.contains("no bodies") && !std::path::Path::new(&path).exists(), "{command} {off}: {refused}");
        }
    }
    let id = s.doc.find_feature("Rim line").unwrap().id;
    for asked in [json!(true), json!("Rim line"), json!(["Rim line"]), json!([id])] {
        for command in ["file.export", "file.export_step"] {
            let reply = s.execute(command, &json!({"path": path, "sketch_curves": asked})).unwrap();
            assert!(reply.get("warnings").is_none(), "{asked}: {reply}");
            let sets = StepFile::read(&path).sets();
            let [(name, curves)] = &sets[..] else { panic!("{sets:?}") };
            assert_eq!(name, "Rim line");
            assert_rim_line(curves, 0.0);
        }
    }
    let _ = std::fs::remove_file(&path);
}

/// #40200: the curves of a component's sketch are in the component's product, which the assembly
/// places, so in a component moved by (100, 0, 0) they are 100 mm along X; in a flat file the
/// points themselves are. A second placement is a second set there, named for its occurrence.
#[test]
fn sketch_curves_are_where_the_component_is_placed() {
    let mut s = crate::session();
    run(&mut s, json!([{"command":"component.create","params":{"name":"Rim","grounded":false}}]));
    rim_line(&mut s, "Rim line");
    run(
        &mut s,
        json!([
            {"command":"component.activate","params":{"component":"root"}},
            {"command":"occurrence.move","params":{"occurrence":"Rim:1","translate":[100,0,0],"capture":true}}
        ]),
    );
    let path = export_path("placed.step");
    s.execute("file.export_step", &json!({"path": path, "sketch_curves": true})).unwrap();
    let file = StepFile::read(&path);
    let sets = file.sets();
    let [(_, curves)] = &sets[..] else { panic!("{sets:?}") };
    assert_rim_line(curves, 0.0);
    // The one occurrence's placement: from the product's own origin to 100 mm along X.
    let [placement] = file.of_kind("ITEM_DEFINED_TRANSFORMATION")[..] else { panic!("one placement") };
    let (a, b) = (file.origin(&placement[2]), file.origin(&placement[3]));
    assert_eq!([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [100.0, 0.0, 0.0]);

    s.execute("file.export_step", &json!({"path": path, "sketch_curves": true, "structure": "products"})).unwrap();
    let sets = StepFile::read(&path).sets();
    let [(name, curves)] = &sets[..] else { panic!("{sets:?}") };
    assert_eq!(name, "Rim line");
    assert_rim_line(curves, 100.0);

    run(&mut s, json!([{"command":"occurrence.copy","params":{"component":"Rim","translate":[0,0,0]}}]));
    s.execute("file.export_step", &json!({"path": path, "sketch_curves": true, "structure": "products"})).unwrap();
    let sets = StepFile::read(&path).sets();
    let names: Vec<&str> = sets.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["Rim line", "Rim line (Rim:2)"]);
    let _ = std::fs::remove_file(&path);
}

/// #40200 with #31156: bodies chosen for a STEP file keep their components, and a sketch is in the
/// part of its own, at the placements it is written at and at no other. `Rim` holds a plate and the
/// rim line and is placed twice in `Wheel`, the second time 100 mm along X; `Pin` holds a body
/// alone, and the design itself a sketch.
#[test]
fn sketch_curves_beside_chosen_bodies_are_in_the_parts_placed_there() {
    let mut s = crate::session();
    let solid = |name: &str| json!({"command":"solid.box","params":{"length":40,"width":30,"height":5,"body_name":name}});
    run(
        &mut s,
        json!([{"command":"component.create","params":{"name":"Wheel"}}, {"command":"component.create","params":{"name":"Rim"}}, solid("Plate")]),
    );
    rim_line(&mut s, "Rim line");
    run(
        &mut s,
        json!([
            {"command":"component.activate","params":{"component":"Wheel"}},
            {"command":"occurrence.copy","params":{"component":"Rim","translate":[100,0,0]}},
            {"command":"component.activate","params":{"component":"root"}},
            {"command":"component.create","params":{"name":"Pin"}},
            solid("Bolt"),
            {"command":"component.activate","params":{"component":"root"}}
        ]),
    );
    rim_line(&mut s, "Own line");
    let of = |name: &str| s.doc.occurrences.iter().find(|o| o.name == name).unwrap().id;
    let second = json!([of("Wheel:1"), of("Rim:2")]);
    let (first_rim, second_rim, own) = (("/Wheel:1/Rim:1", 0.0, "Rim line"), ("/Wheel:1/Rim:2", 100.0, "Rim line"), ("", 0.0, "Own line"));
    let path = export_path("chosen.step");
    // The places of the curves, the solids and the products of `Rim` in the file, and the reply.
    let written = |s: &mut Session, p: Value| {
        let mut p = p;
        p["path"] = json!(path);
        let [a, b] = ["file.export", "file.export_step"].map(|command| {
            let reply = s.execute(command, &p).unwrap_or_else(|e| panic!("{command} {p}: {e}"));
            let file = StepFile::read(&path);
            for (_, curves) in file.sets() {
                assert_rim_line(&curves, 0.0);
            }
            let rims = file.of_kind("PRODUCT").iter().filter(|p| p[1] == "'Rim'").count();
            (file.placed_sets(), file.of_kind("MANIFOLD_SOLID_BREP").len(), rims, reply["warnings"].to_string())
        });
        assert_eq!(a, b, "{p}");
        a
    };
    let check = |s: &mut Session, p: Value, places: &[(&str, f64, &str)], solids: usize, rims: usize| {
        let (sets, bodies, products, warnings) = written(s, p.clone());
        let places: Vec<(String, f64, String)> = places.iter().map(|(under, x, name)| (under.to_string(), *x, name.to_string())).collect();
        assert_eq!((sets, bodies, products, warnings.as_str()), (places, solids, rims, "null"), "{p}");
    };
    let (plate, copy) = ("Plate", "Plate (Wheel:1/Rim:2)");
    // Shown sketches are beside the chosen body only: at the placement it was chosen at.
    check(&mut s, json!({"bodies": [copy], "sketch_curves": true}), &[second_rim], 1, 1);
    check(&mut s, json!({"bodies": [plate], "sketch_curves": true}), &[first_rim], 1, 1);
    // A named one is at each of its placements, also at those without a chosen body. The two differ
    // where one has the body, and are one part where neither has.
    check(&mut s, json!({"bodies": [plate], "sketch_curves": ["Rim line"]}), &[first_rim, second_rim], 1, 2);
    check(&mut s, json!({"bodies": ["Bolt"], "sketch_curves": ["Rim line"]}), &[first_rim, second_rim], 1, 1);
    // Every body named is the whole design, the design's own sketch with it.
    check(&mut s, json!({"bodies": [plate, copy, "Bolt"], "sketch_curves": true}), &[own, first_rim, second_rim], 2, 1);
    // Beside a body with no sketch there is none, and the reply says so.
    let (sets, solids, rims, warnings) = written(&mut s, json!({"bodies": ["Bolt"], "sketch_curves": true}));
    assert_eq!((sets.len(), solids, rims), (0, 1, 0));
    assert!(warnings.contains("no visible sketch has curves"), "{warnings}");

    // A body hidden alone is left out of its part. The sketch beside it is still shown, so it stays.
    run(&mut s, json!([{"command":"browser.visibility","params":{"items":[copy],"visible":false}}]));
    check(&mut s, json!({"visible_only": true, "sketch_curves": true}), &[own, first_rim, second_rim], 2, 2);
    // With the placement hidden, so is its sketch. Both plates chosen by name are then two parts
    // that differ by the curves alone.
    run(&mut s, json!([{"command":"browser.visibility","params":{"paths":[second],"visible":false}}]));
    check(&mut s, json!({"visible_only": true, "sketch_curves": true}), &[own, first_rim], 2, 1);
    check(&mut s, json!({"bodies": [plate, copy], "sketch_curves": true}), &[first_rim], 2, 2);
    let _ = std::fs::remove_file(&path);
}

/// #40200: beside a solid the curves are one more thing in the file, the solid keeping its volume;
/// without the parameter, or with it off, the file is the same to the byte but for its date.
#[test]
fn sketch_curves_beside_a_solid_leave_the_solid_as_it_is() {
    let mut s = crate::session();
    run(&mut s, json!([{"command":"solid.box","params":{"length":40,"width":30,"height":5,"body_name":"Plate"}}]));
    let path = export_path("beside.step");
    let write = |s: &mut Session, p: Value| {
        let mut p = p;
        p["path"] = json!(path);
        let reply = s.execute("file.export_step", &p).unwrap();
        // The header's time stamp is the one line that changes from one export to the next.
        let text = std::fs::read_to_string(&path).unwrap();
        (text.lines().filter(|l| !l.starts_with("FILE_NAME(")).collect::<Vec<_>>().join("\n"), reply)
    };
    let (before, _) = write(&mut s, json!({}));
    // On, with no sketch to write: the solid is written, and the reply says so.
    let (alone, reply) = write(&mut s, json!({"sketch_curves": true}));
    assert_eq!(alone, before);
    assert!(reply["warnings"].to_string().contains("no visible sketch has curves"), "{reply}");
    rim_line(&mut s, "Rim line");
    assert_eq!(write(&mut s, json!({})).0, before);
    assert_eq!(write(&mut s, json!({"sketch_curves": false})).0, before);

    write(&mut s, json!({"sketch_curves": true}));
    let sets = StepFile::read(&path).sets();
    let [(_, curves)] = &sets[..] else { panic!("{sets:?}") };
    assert_rim_line(curves, 0.0);
    let imported = step_import(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(imported.bodies.len(), 1);
    let volume = measure(&imported.bodies[0].body).unwrap().volume;
    assert!((volume - 6000.0).abs() < 1e-6, "{volume}");
    // A hidden sketch is left out unless it is named, and `visible_only` with the solid hidden
    // leaves the curves alone in the file.
    run(&mut s, json!([{"command":"browser.visibility","params":{"items":["Plate"],"visible":false}}]));
    write(&mut s, json!({"sketch_curves": true, "visible_only": true}));
    let file = StepFile::read(&path);
    assert_eq!((file.of_kind("MANIFOLD_SOLID_BREP").len(), file.sets().len()), (0, 1));
    let _ = std::fs::remove_file(&path);
}

/// #40200: `sketch_curves_only` writes the sketches asked for and no body, in STEP and IGES and in a
/// design with components, as a right-click on a sketch exports that one. It takes curves to write,
/// and no choice of bodies beside them. Every body named is the whole design, the sketches of a
/// component without a body among them; one of two bodies takes only the sketches placed with it.
#[test]
fn one_sketch_exports_without_the_bodies_beside_it() {
    let mut s = crate::session();
    run(
        &mut s,
        json!([
            {"command":"solid.box","params":{"length":40,"width":30,"height":5,"body_name":"Plate"}},
            {"command":"component.create","params":{"name":"Rim"}}
        ]),
    );
    rim_line(&mut s, "Rim line");
    rim_line(&mut s, "Other line");
    let path = export_path("one.step");
    s.execute("file.export", &json!({"path": path, "sketch_curves": ["Rim line"], "sketch_curves_only": true})).unwrap();
    let file = StepFile::read(&path);
    let sets = file.sets();
    let [(name, curves)] = &sets[..] else { panic!("{sets:?}") };
    assert_eq!((name.as_str(), file.of_kind("MANIFOLD_SOLID_BREP").len()), ("Rim line", 0));
    assert_rim_line(curves, 0.0);
    let _ = std::fs::remove_file(&path);
    let path = export_path("one.igs");
    s.execute("file.export", &json!({"path": path, "sketch_curves": ["Rim line"], "sketch_curves_only": true})).unwrap();
    let file = IgesFile::read(&path);
    assert_eq!([110, 100, 126, 402, 186, 144].map(|kind| file.count(kind)), [1, 1, 1, 1, 0, 0]);
    let _ = std::fs::remove_file(&path);
    let beside_plate = export_path("beside-plate.step");
    let sets_beside_plate = |s: &mut Session| {
        s.execute("file.export_step", &json!({"path": beside_plate, "bodies": ["Plate"], "sketch_curves": true})).unwrap();
        StepFile::read(&beside_plate).sets().len()
    };
    assert_eq!(sets_beside_plate(&mut s), 2);
    run(&mut s, json!([{"command":"solid.box","params":{"length":5,"width":5,"height":5,"body_name":"Pin"}}]));
    assert_eq!(sets_beside_plate(&mut s), 0);
    let _ = std::fs::remove_file(&beside_plate);
    for (p, says) in [
        (json!({"sketch_curves_only": true}), "needs `sketch_curves`"),
        (json!({"sketch_curves": true, "sketch_curves_only": true, "bodies": ["Plate"]}), "leave out `bodies`"),
        (json!({"sketch_curves": true, "sketch_curves_only": true, "visible_only": true}), "leave out `bodies`"),
        (json!({"sketch_curves": true, "sketch_curves_only": "yes"}), "sketch_curves_only"),
    ] {
        let mut p = p;
        p["path"] = json!(path);
        let error = s.execute("file.export", &p).unwrap_err().to_string();
        assert!(error.contains(says) && !std::path::Path::new(&path).exists(), "{p}: {error}");
    }
}

/// #40200: construction curves and points are left out. A sketch with nothing else is a message
/// and no file; one that does not exist, a feature that is no sketch and a format or a writer that
/// holds no curves are refused by name.
#[test]
fn a_sketch_without_curves_to_export_says_so() {
    let mut s = crate::session();
    run(
        &mut s,
        json!([
            {"command":"sketch.create","params":{"plane":"XY","name":"Guides"}},
            {"command":"sketch.line","params":{"points":[[0,0],[40,10]],"construction":true}},
            {"command":"sketch.point","params":{"point":[5,5]}},
            {"command":"sketch.finish","params":{}}
        ]),
    );
    let path = export_path("guides.step");
    let _ = std::fs::remove_file(&path);
    let mut refused = |p: Value| {
        let mut p = p;
        p["path"] = p.get("path").cloned().unwrap_or_else(|| json!(path));
        let error = s.execute("file.export", &p).unwrap_err().to_string();
        assert!(!std::path::Path::new(p["path"].as_str().unwrap()).exists(), "{p}: a file was written");
        error
    };
    for asked in [json!(true), json!(["Guides"])] {
        let error = refused(json!({"sketch_curves": asked}));
        assert!(error.contains("Guides") && error.contains("no curves to export"), "{asked}: {error}");
    }
    assert!(refused(json!({"sketch_curves": ["Rim"]})).contains("Rim"));
    assert!(refused(json!({"sketch_curves": 5})).contains("`sketch_curves` must be"));
    assert!(refused(json!({"sketch_curves": true, "writer": "cadmpeg"})).contains("cadmpeg"));
    assert!(refused(json!({"sketch_curves": true, "path": export_path("guides.stl")})).contains("`sketch_curves` is for STEP"));
}

/// Planar curves are exact too (#40200): a rectangle with a round hole, an ellipse and a fit point
/// spline on a sketch plane are lines, circles, an ellipse and one spline, the ellipse and the
/// circle whole, while the construction line beside them is left out.
#[test]
fn planar_sketch_curves_export_as_what_they_are() {
    let mut s = crate::session();
    run(
        &mut s,
        json!([
            {"command":"sketch.create","params":{"plane":"XZ","name":"Outline"}},
            {"command":"sketch.rectangle.two_point","params":{"p0":[0,0],"p1":[30,20]}},
            {"command":"sketch.circle.center","params":{"center":[10,10],"radius":4}},
            {"command":"sketch.ellipse","params":{"center":[60,10],"major":[70,10],"minor_radius":4}},
            {"command":"sketch.spline.fit_point","params":{"points":[[0,40],[20,48],[40,40],[60,50]]}},
            {"command":"sketch.line","params":{"points":[[0,0],[100,50]],"construction":true}},
            {"command":"sketch.finish","params":{}}
        ]),
    );
    let path = export_path("outline.step");
    let reply = s.execute("file.export_step", &json!({"path": path, "sketch_curves": ["Outline"]})).unwrap();
    assert!(reply.get("warnings").is_none(), "{reply}");
    let sets = StepFile::read(&path).sets();
    let [(_, curves)] = &sets[..] else { panic!("{sets:?}") };
    let mut kinds: Vec<&str> = curves.iter().map(|c| c.kind.as_str()).collect();
    kinds.sort_unstable();
    assert_eq!(kinds, ["B_SPLINE_CURVE_WITH_KNOTS", "CIRCLE", "ELLIPSE", "LINE", "LINE", "LINE", "LINE"]);
    let lines: f64 = curves.iter().filter(|c| c.kind == "LINE").map(|c| c.length).sum();
    assert!((lines - 100.0).abs() < 1e-9, "{lines}");
    // On XZ: nothing leaves the plane, and the spline ends on its first and last points.
    let spline = curves.iter().find(|c| c.kind.starts_with("B_SPLINE")).unwrap();
    assert!(curves.iter().flat_map(|c| &c.points).all(|p| p[1].abs() < 1e-9), "{curves:?}");
    let ends = [spline.points.first().unwrap(), spline.points.last().unwrap()];
    assert!(ends[0][0].abs() < 1e-9 && (ends[1][0] - 60.0).abs() < 1e-9, "{ends:?}");
    let _ = std::fs::remove_file(&path);
}

/// An IGES file's entities by directory entry, read far enough to find the curves of sketches.
struct IgesFile(std::collections::BTreeMap<i64, IgesEntity>);

struct IgesEntity {
    kind: i64,
    form: i64,
    status: String,
    transform: i64,
    params: Vec<String>,
}

impl IgesFile {
    fn read(path: &str) -> Self {
        let text = std::fs::read_to_string(path).unwrap();
        let section = |c: u8| text.lines().filter(|l| l.as_bytes().get(72) == Some(&c)).collect::<Vec<_>>();
        let mut data: std::collections::BTreeMap<i64, String> = Default::default();
        for l in section(b'P') {
            data.entry(l[64..72].trim().parse().unwrap()).or_default().push_str(l[..64].trim_end());
        }
        let field = |l: &str, i: usize| l[8 * i..8 * (i + 1)].trim().parse::<i64>().unwrap();
        let entity = |pair: &[&str]| {
            let entry = pair[0][73..].trim().parse::<i64>().unwrap();
            let params = data[&entry].trim_end_matches(';').split(',').skip(1).map(str::to_string).collect();
            let entity =
                IgesEntity { kind: field(pair[0], 0), form: field(pair[1], 4), status: pair[0][64..72].into(), transform: field(pair[0], 6), params };
            (entry, entity)
        };
        IgesFile(section(b'D').chunks(2).map(entity).collect())
    }

    fn numbers(&self, entry: i64) -> Vec<f64> {
        self.0[&entry].params.iter().map_while(|x| x.replace('D', "E").parse().ok()).collect()
    }

    fn count(&self, kind: i64) -> usize {
        self.0.values().filter(|e| e.kind == kind).count()
    }

    /// The name an entity has by its name property (406 form 15), the last of its parameters.
    fn name(&self, entity: &IgesEntity) -> String {
        let property = &self.0[&entity.params.last().unwrap().parse().unwrap()];
        assert_eq!((property.kind, property.form), (406, 15));
        property.params[1].split_once('H').unwrap().1.to_string()
    }

    fn curve(&self, entry: i64) -> FileCurve {
        let entity = &self.0[&entry];
        assert_eq!(entity.status, "00020000", "a member of the group that stands on its own as well");
        let n = self.numbers(entry);
        let points = |v: &[f64]| v.as_chunks::<3>().0.to_vec();
        let (kind, length, points) = match entity.kind {
            110 => ("LINE", (0..3).map(|i| (n[i + 3] - n[i]).det_powi(2)).sum::<f64>().sqrt(), points(&n[..6])),
            // An arc in its own plane, counter-clockwise from its start to its end.
            100 => {
                let (x, y) = (|i: usize| n[i] - n[1], |i: usize| n[i] - n[2]);
                let sweep = (y(6).det_atan2(x(5)) - y(4).det_atan2(x(3))).rem_euclid(std::f64::consts::TAU);
                let m = self.numbers(entity.transform);
                let place = |u: f64, v: f64| [0, 1, 2].map(|i| m[4 * i] * u + m[4 * i + 1] * v + m[4 * i + 2] * n[0] + m[4 * i + 3]);
                ("CIRCLE", sweep * x(3).det_hypot(y(4)), vec![place(n[3], n[4]), place(n[5], n[6])])
            }
            126 => {
                let (last, degree) = (n[0] as usize, n[1] as usize);
                let first = 6 + (last + degree + 2) + (last + 1);
                ("B_SPLINE_CURVE_WITH_KNOTS", f64::NAN, points(&n[first..first + 3 * (last + 1)]))
            }
            other => panic!("{other}"),
        };
        FileCurve { name: self.name(entity), kind: kind.into(), length, points }
    }

    /// The groups (402 form 7) by name, with their curves.
    fn sets(&self) -> Vec<(String, Vec<FileCurve>)> {
        let group = |e: &IgesEntity| {
            let members = e.params[0].parse::<usize>().unwrap();
            (self.name(e), e.params[1..=members].iter().map(|m| self.curve(m.parse().unwrap())).collect())
        };
        self.0.values().filter(|e| (e.kind, e.form) == (402, 7)).map(group).collect()
    }
}

/// #40200: an IGES file has the sketch's line, arc and spline as one entity each of 110, 100 and
/// 126, in one group with the sketch's name, 100 mm along X for a component moved there. Beside a
/// solid it keeps the solid, and without the parameter the file is as before.
#[test]
fn an_iges_file_has_the_curves_of_a_3d_sketch_as_one_named_group() {
    let mut s = crate::session();
    run(&mut s, json!([{"command":"component.create","params":{"name":"Rim","grounded":false}}]));
    rim_line(&mut s, "Rim line");
    let path = export_path("rim.igs");
    let _ = std::fs::remove_file(&path);
    let refused = s.execute("file.export", &json!({"path": path})).unwrap_err().to_string();
    assert!(refused.contains("no bodies") && !std::path::Path::new(&path).exists(), "{refused}");
    let check = |s: &mut Session, asked: Value, by: f64| {
        let reply = s.execute("file.export", &json!({"path": path, "sketch_curves": asked})).unwrap();
        assert!(reply.get("warnings").is_none(), "{reply}");
        let file = IgesFile::read(&path);
        assert_eq!([110, 100, 126, 402].map(|kind| file.count(kind)), [1; 4]);
        let sets = file.sets();
        let [(name, curves)] = &sets[..] else { panic!("{sets:?}") };
        assert_eq!(name, "Rim line");
        assert_rim_line(curves, by);
        std::fs::read_to_string(&path).unwrap()
    };
    check(&mut s, json!(["Rim line"]), 0.0);
    run(
        &mut s,
        json!([
            {"command":"component.activate","params":{"component":"root"}},
            {"command":"occurrence.move","params":{"occurrence":"Rim:1","translate":[100,0,0],"capture":true}}
        ]),
    );
    check(&mut s, json!(true), 100.0);

    run(&mut s, json!([{"command":"solid.box","params":{"length":40,"width":30,"height":5,"body_name":"Plate"}}]));
    for asked in [json!(true), Value::Null, json!(false)] {
        s.execute("file.export", &json!({"path": path, "sketch_curves": asked})).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let decode = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
        let imported = step_import(&solidcraft_kernel::iges_to_step_bytes(text.as_bytes(), &decode).unwrap().0).unwrap();
        assert_eq!(imported.bodies.len(), 1);
        let volume = measure(&imported.bodies[0].body).unwrap().volume;
        assert!((volume - 6000.0).abs() < 1e-6, "{volume}");
        assert_eq!(IgesFile::read(&path).sets().len(), usize::from(asked == json!(true)));
    }
    let _ = std::fs::remove_file(&path);
}

/// #40200 with #39408: an IGES file names a sketch's group as it names a body: in ASCII, apart from
/// every body and sketch with another name, and the reply says what became of the name.
#[test]
fn an_iges_file_keeps_different_sketch_names_different() {
    let mut s = crate::session();
    run(&mut s, json!([{"command":"solid.box","params":{"length":40,"width":30,"height":5,"body_name":"底板"}}]));
    for name in ["盖板", "Rim line", "天板"] {
        rim_line(&mut s, name);
    }
    let path = export_path("names.igs");
    let reply = s.execute("file.export", &json!({"path": path, "sketch_curves": true})).unwrap();
    let file = IgesFile::read(&path);
    let names: Vec<String> = file.sets().into_iter().map(|(name, _)| name).collect();
    assert_eq!(names, ["__ (2)", "Rim line", "__ (3)"]);
    let solid = file.0.values().find(|e| e.kind == 186).unwrap();
    assert_eq!(file.name(solid), "__");
    let warnings: Vec<&str> = reply["warnings"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    let [body, sketches] = warnings[..] else { panic!("{warnings:?}") };
    assert!(body.contains("1 body name is") && body.contains("`底板` as `__`"), "{body}");
    assert!(sketches.contains("2 sketch names are") && sketches.contains("`盖板` as `__ (2)`, `天板` as `__ (3)`"), "{sketches}");
    let _ = std::fs::remove_file(&path);
}

/// The boxes of `bodies` (their names, lengths and places along Y; 20 wide and 10 high) as a STEP
/// file at `path` whose header names SolidWorks.
fn write_as_solidworks(path: &str, bodies: &[(&str, f64, f64)]) {
    let mut s = crate::session();
    for (name, length, y) in bodies {
        run(
            &mut s,
            json!([{"command":"solid.box","params":{"length":length,"width":20,"height":10,"corner":[0, y, 0],"operation":"new","body_name":name}}]),
        );
    }
    s.execute("file.export", &json!({"path": path})).unwrap();
    let ours = std::fs::read_to_string(path).unwrap();
    let text = ours.replace("'SolidCraft'", "'SolidWorks 2021'");
    assert_ne!(ours, text, "the header names the program");
    std::fs::write(path, text).unwrap();
}

/// #8196: a linked STEP file SolidWorks wrote names its body after the part, not after the last
/// feature. The link keeps the file's own name, as links saved before did, so the body is found
/// when the file changes and the name the design gave it stays.
#[test]
fn a_linked_solidworks_files_body_keeps_the_name_it_was_given() {
    let path = export_path("cap.step");
    write_as_solidworks(&path, &[("Chamfer8", 30.0, 0.0)]);
    let mut s = crate::session();
    let made = s.execute("file.insert_step", &json!({"path": path})).unwrap();
    let (component, feature) = (made["component"].as_u64().unwrap(), made["feature"].as_u64().unwrap());
    let body = s.doc.feature(feature).unwrap().body_names[0].clone();
    assert_ne!(body, "Chamfer8");
    assert_eq!(s.doc.links[&component].source_names, ["Chamfer8"]);

    s.execute("body.rename", &json!({"body": body, "name": "End cap"})).unwrap();
    write_as_solidworks(&path, &[("Chamfer8", 40.0, 0.0)]);
    s.execute("component.update_links", &json!({})).unwrap();
    assert_eq!(s.doc.feature(feature).unwrap().body_names, ["End cap"]);
    assert_eq!(s.doc.links[&component].source_names, ["Chamfer8"]);
    let _ = std::fs::remove_file(&path);
}

/// #8196: the bodies of one SolidWorks part are all named after the part. The name and the
/// material each was given stay on it when the file lists the bodies the other way round and when
/// the first one is gone, and a new body is named after the part. By hand: 30 x 20 x 10 = 6000,
/// 50 x 20 x 10 = 10000 and 70 x 20 x 10 = 14000.
#[test]
fn a_linked_solidworks_files_bodies_keep_their_own_settings() {
    let (cap, mount, new) = (("Chamfer8", 30.0, 0.0), ("Fillet1", 50.0, 100.0), ("Boss-Extrude4", 70.0, 200.0));
    for (then, expected) in [
        (vec![mount, cap], vec![("Mount", "Aluminum", 10000.0), ("End cap", "Steel", 6000.0)]),
        (vec![mount], vec![("Mount", "Aluminum", 10000.0)]),
        (vec![new, mount], vec![("", "", 14000.0), ("Mount", "Aluminum", 10000.0)]),
    ] {
        let path = export_path("bracket.step");
        write_as_solidworks(&path, &[cap, mount]);
        let mut s = crate::session();
        let made = s.execute("file.insert_step", &json!({"path": path})).unwrap();
        let feature = made["feature"].as_u64().unwrap();
        let named = s.doc.feature(feature).unwrap().body_names.clone();
        for (at, (name, material)) in [("End cap", "Steel"), ("Mount", "Aluminum")].into_iter().enumerate() {
            let body = s.model.state().bodies[at].name.clone();
            s.execute("body.rename", &json!({"body": body, "name": name})).unwrap();
            s.execute("material.assign", &json!({"bodies": [name], "material": material})).unwrap();
        }
        write_as_solidworks(&path, &then);
        s.execute("component.update_links", &json!({})).unwrap();
        let state = s.model.state();
        assert_eq!(state.bodies.len(), expected.len(), "{then:?}");
        for (body, (name, material, volume)) in state.bodies.iter().zip(expected) {
            if name.is_empty() {
                assert!(body.name.starts_with(&named[0]), "{then:?}: {} beside {named:?}", body.name);
            } else {
                assert_eq!(body.name, name, "{then:?}");
                assert_eq!(s.doc.materials[name], material, "{then:?}");
            }
            let actual = measure(&body.body).unwrap().volume;
            assert!((actual - volume).abs() < 1e-6 * volume, "{then:?}: {name} {actual}");
        }
        let _ = std::fs::remove_file(&path);
    }
}

/// One body of a STEP file as it reads back: its name, volume and colour, and each face's area with
/// the colour it is shown in, sorted.
#[derive(Clone, Debug, PartialEq)]
struct ReadBody {
    name: String,
    volume: String,
    color: Option<[u8; 3]>,
    faces: Vec<(String, Option<[u8; 3]>)>,
}

impl ReadBody {
    fn areas(&self, color: Option<[u8; 3]>) -> Vec<&str> {
        self.faces.iter().filter(|(_, shown)| *shown == color).map(|(area, _)| area.as_str()).collect()
    }
}

/// A file `name` in a new folder of its own: tests run side by side, and a STEP file says its name.
fn own_path(name: &str) -> String {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let folder = export_path(&NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed).to_string());
    std::fs::create_dir_all(&folder).unwrap();
    std::path::Path::new(&folder).join(name).to_string_lossy().into_owned()
}

fn remove_own(path: &str) {
    if let Some(folder) = std::path::Path::new(path).parent() {
        let _ = std::fs::remove_dir_all(folder);
    }
}

/// `text` opened as a design: its bodies where they are placed.
fn read_bodies(text: &str) -> Vec<ReadBody> {
    let to8 = |color: [f32; 3]| color.map(|channel| (channel * 255.0).round() as u8);
    let path = own_path("read-back.step");
    std::fs::write(&path, text).unwrap();
    let mut s = crate::session();
    s.execute("doc.open", &json!({"path": path})).unwrap();
    remove_own(&path);
    let painted = s.doc.painted(&s.world_state().unwrap());
    let mut read: Vec<ReadBody> = painted
        .bodies
        .iter()
        .map(|b| {
            let color = b.body.color().map(to8);
            let own = |face: usize| b.body.paint().and_then(|p| p.faces.iter().find(|f| f.face == face)).map(|f| to8(f.color));
            let area = |face: usize| format!("{:.1}", b.body.face_area(face).unwrap().unwrap());
            let mut faces: Vec<_> = (0..b.body.face_count()).map(|face| (area(face), own(face).or(color))).collect();
            faces.sort();
            ReadBody { name: b.name.clone(), volume: format!("{:.3}", measure(&b.body).unwrap().volume), color, faces }
        })
        .collect();
    read.sort_by(|a, b| a.name.cmp(&b.name));
    read
}

/// The STEP text `s` writes with `params`, and the reply.
fn step_text(s: &mut Session, command: &str, mut params: Value) -> (String, Value) {
    let path = own_path("identification.step");
    params["path"] = json!(path);
    let reply = s.execute(command, &params).unwrap_or_else(|e| panic!("{command} {params}: {e}"));
    let text = std::fs::read_to_string(&path).unwrap();
    remove_own(&path);
    (text, reply)
}

/// How many of each record that is not about looks a STEP file holds.
fn shape_records(text: &str) -> std::collections::BTreeMap<String, usize> {
    let looks = ["COLOUR", "STYLE", "FILL_AREA", "PRESENTATION", "DRAUGHTING", "RENDERING", "TRANSPARENT", "CURVE_FONT"];
    let mut records = std::collections::BTreeMap::new();
    for line in text.lines().filter_map(|line| line.trim_start().strip_prefix('#')) {
        let Some((_, record)) = line.split_once('=') else { continue };
        let kind = record.trim_start().split('(').next().unwrap_or_default().to_string();
        if !looks.iter().any(|look| kind.contains(look)) {
            *records.entry(kind).or_default() += 1;
        }
    }
    records
}

const BLUE: Option<[u8; 3]> = Some([0x12, 0x45, 0x78]);
const RED: Option<[u8; 3]> = Some([255, 0, 0]);

/// #45755: a blue box marked red is blue in a STEP file, whatever the view shows, and red with
/// `identification_colors`, in every edition and form of the file. Nothing else in the file and
/// nothing in the design changes.
#[test]
fn a_step_file_has_the_identification_color_only_when_asked() {
    let mut s = crate::session();
    let script = json!([
        {"command": "solid.box", "params": {"length": 40, "width": 30, "height": 10, "body_name": "Box"}},
        {"command": "appearance.assign", "params": {"bodies": ["Box"], "color": "#124578"}},
        {"command": "appearance.identification_color", "params": {"body": "Box", "color": "#ff0000"}},
    ]);
    run(&mut s, script);
    let without_color = |text: &str| text.lines().filter(|line| !line.contains("COLOUR_RGB(")).collect::<Vec<_>>().join("\n");
    let forms = [json!({}), json!({"ap242_edition": 2}), json!({"ap242_edition": 3}), json!({"ap242_edition": 4}), json!({"structure": "products"})];
    let mut files = Vec::new();
    for shown in [true, false] {
        s.execute("inspect.colored_components", &json!({"enabled": shown})).unwrap();
        let (design, undo) = (s.doc.to_json(), s.undo.len());
        for (command, params) in forms.iter().map(|p| ("file.export_step", p)).chain([("file.export", &forms[0])]) {
            let mut with = |value: Value| {
                let mut params = params.clone();
                params["identification_colors"] = value;
                step_text(&mut s, command, params).0
            };
            let (off, on) = (with(json!(false)), with(json!(true)));
            assert_eq!(with(Value::Null), off);
            assert_eq!(step_text(&mut s, command, params.clone()).0, off, "{command} {params}: off is the default");
            let (blue, red) = (read_bodies(&off), read_bodies(&on));
            assert_eq!((blue.len(), blue[0].areas(BLUE).len(), blue[0].color), (1, 6, BLUE), "{command} {params}");
            assert_eq!((red.len(), red[0].areas(RED).len(), red[0].color), (1, 6, RED), "{command} {params}");
            assert_eq!((&red[0].volume, &red[0].name), (&blue[0].volume, &blue[0].name));
            assert_eq!(without_color(&on), without_color(&off), "{command} {params}: only the colour differs");
            files.push((off, on));
        }
        assert_eq!((s.doc.to_json(), s.undo.len()), (design, undo), "the design and its undo list stay as they are");
        assert_eq!(s.colored_components.is_some(), shown, "so does the view");
    }
    let (shown, hidden) = files.split_at(files.len() / 2);
    assert_eq!(shown, hidden, "the view does not change the file");
}

/// #45755: a marked pocket in a blue plate, one wall of it parted by a later slot, and a second
/// body without a mark: the faces left of the pocket are red, the slot is not, and the second
/// body keeps its finish and the look of its one painted face.
#[test]
fn a_step_file_marks_what_is_left_of_a_pocket_and_nothing_else() {
    let mut s = crate::session();
    let script = json!([
        {"command": "solid.box", "params": {"length": 40, "width": 30, "height": 10, "body_name": "Plate"}},
        {"command": "appearance.assign", "params": {"bodies": ["Plate"], "color": "#124578"}},
        {"command": "solid.box", "params": {"length": 20, "width": 10, "height": 4, "corner": [10, 10, 6], "operation": "cut", "targets": ["Plate"]}},
    ]);
    run(&mut s, script);
    let pocket = s.doc.features.last().unwrap().id;
    let script = json!([
        {"command": "appearance.identification_color", "params": {"feature": pocket, "color": "#ff0000"}},
        {"command": "solid.box", "params": {"length": 4, "width": 15, "height": 5, "corner": [18, 15, 5], "operation": "cut", "targets": ["Plate"]}},
        {"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10, "corner": [100, 0, 0], "body_name": "Second"}},
        {"command": "appearance.assign", "params": {"bodies": ["Second"], "color": "#00ff00"}},
        {"command": "appearance.assign", "params": {"faces": [[105, 5, 10]], "color": "#ffff00"}},
    ]);
    run(&mut s, script);
    for params in [json!({}), json!({"structure": "products"})] {
        let mut asked = params.clone();
        asked["identification_colors"] = json!(true);
        // What the view shows of the plate and the second body, which nobody marked, is not in the file.
        let mut files = [true, false].into_iter().flat_map(|keep| [true, false].map(|shown| (keep, shown))).map(|(keep, shown)| {
            s.execute("inspect.colored_components", &json!({"enabled": shown, "keep_original": keep})).unwrap();
            assert_eq!((s.keep_original_looks, s.colored_components.is_some()), (keep, shown));
            [&params, &asked].map(|params| step_text(&mut s, "file.export_step", params.clone()).0)
        });
        let [off, on] = files.next().unwrap();
        assert!(files.all(|others| others == [off.as_str(), on.as_str()]), "{params}: the view changes the file");
        let (finish, marked) = (read_bodies(&off), read_bodies(&on));
        assert_eq!(finish.len(), 2);
        assert_eq!(finish[0].areas(BLUE).len(), finish[0].faces.len(), "{:?}", finish[0]);
        // The floor without the slot, three whole walls and the two pieces of the fourth.
        assert_eq!(marked[0].areas(RED), ["180.0", "32.0", "32.0", "40.0", "40.0", "80.0"], "{:?}", marked[0]);
        assert_eq!(marked[0].areas(BLUE).len(), finish[0].faces.len() - 6, "{:?}", marked[0]);
        assert_eq!(marked[0].color, BLUE);
        assert_eq!(marked[1], finish[1], "the second body");
        assert_eq!((marked[1].color, marked[1].areas(Some([255, 255, 0])).len()), (Some([0, 255, 0]), 1));
        assert_eq!(marked[0].volume, finish[0].volume);
        assert_eq!(shape_records(&on), shape_records(&off));
    }

    // What an imported file painted stays under a mark on another body, and lies under one on its own.
    let (file, _) = step_text(&mut s, "file.export_step", json!({}));
    let path = own_path("painted.step");
    std::fs::write(&path, file).unwrap();
    let mut s = crate::session();
    s.execute("doc.open", &json!({"path": path})).unwrap();
    remove_own(&path);
    let names: Vec<String> = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
    let [plate, second] = ["Plate", "Second"].map(|end| names.iter().find(|name| name.contains(end)).unwrap().clone());
    s.execute("appearance.identification_color", &json!({"body": plate, "color": "#ff0000"})).unwrap();
    let marked = read_bodies(&step_text(&mut s, "file.export_step", json!({"identification_colors": true})).0);
    assert_eq!(marked[0].areas(RED).len(), marked[0].faces.len());
    assert_eq!((marked[1].color, marked[1].areas(Some([255, 255, 0])).len()), (Some([0, 255, 0]), 1));
    s.execute("appearance.identification_color", &json!({"body": second, "color": "#ff0000"})).unwrap();
    let marked = read_bodies(&step_text(&mut s, "file.export_step", json!({"identification_colors": true})).0);
    assert_eq!(marked[1].areas(RED).len(), 6, "{:?}", marked[1]);
}

/// #45755: a red body joined to one without a mark, into either of them: the faces it brought are red
/// in the file and the others keep their finish. Without the option the marks leave no trace.
#[test]
fn a_step_file_marks_only_the_faces_a_marked_body_brought_into_a_join() {
    for (target, tool) in [("Plate", "Tool"), ("Tool", "Plate")] {
        let mut files = Vec::new();
        for marked in [false, true] {
            let mut s = crate::session();
            let script = json!([
                {"command": "solid.box", "params": {"length": 40, "width": 30, "height": 10, "body_name": "Plate"}},
                {"command": "solid.box", "params": {"length": 12, "width": 10, "height": 10, "corner": [10, 10, 5], "body_name": "Tool"}},
                {"command": "appearance.assign", "params": {"bodies": ["Plate", "Tool"], "color": "#124578"}},
            ]);
            run(&mut s, script);
            if marked {
                s.execute("appearance.identification_color", &json!({"body": "Tool", "color": "#ff0000"})).unwrap();
            }
            s.execute("solid.combine", &json!({"operation": "join", "target": target, "tools": [tool]})).unwrap();
            files.push(step_text(&mut s, "file.export_step", json!({})).0);
            files.push(step_text(&mut s, "file.export_step", json!({"identification_colors": true})).0);
        }
        let [plain, plain_on, off, on] = files.as_slice() else { panic!("four files") };
        assert_eq!((plain_on, off), (plain, plain), "into {target}");
        let (finish, read) = (read_bodies(off), read_bodies(on));
        assert_eq!((finish.len(), finish[0].faces.len(), finish[0].areas(BLUE).len()), (1, 11, 11));
        // The four sides of the tool above the plate, and its top.
        assert_eq!(read[0].areas(RED), ["120.0", "50.0", "50.0", "60.0", "60.0"], "into {target}: {:?}", read[0]);
        assert_eq!((read[0].areas(BLUE).len(), read[0].color), (6, BLUE), "into {target}");
        assert_eq!((&read[0].name, &read[0].volume), (&finish[0].name, &finish[0].volume));
        assert_eq!(shape_records(on), shape_records(off));
    }
}

/// #45755: a part placed twice is marked at both placements and stays one part in the file. The
/// mark of a feature wins over its body's, that over the component's and the assembly's, unless
/// one of those shows one color. The colours Component Colors picks by itself are not written.
#[test]
fn a_step_assembly_has_the_marks_of_its_parts_at_every_placement() {
    let mut s = crate::session();
    let assembly = s.execute("component.create", &json!({"name": "Assembly"})).unwrap()["component"].as_u64().unwrap();
    let part = s.execute("component.create", &json!({"name": "Part", "grounded": false})).unwrap();
    let part = part["component"].as_u64().unwrap();
    let script = json!([
        {"command": "solid.box", "params": {"length": 40, "width": 30, "height": 10, "body_name": "Plate"}},
        {"command": "appearance.assign", "params": {"bodies": ["Plate"], "color": "#124578"}},
        {"command": "solid.box", "params": {"length": 20, "width": 10, "height": 4, "corner": [10, 10, 6], "operation": "cut", "targets": ["Plate"]}},
    ]);
    run(&mut s, script);
    let pocket = s.doc.features.last().unwrap().id;
    s.execute("occurrence.copy", &json!({"component": part, "translate": [0, 100, 0]})).unwrap();
    s.execute("inspect.colored_components", &json!({"enabled": true})).unwrap();
    let on = json!({"identification_colors": true});

    let (off, _) = step_text(&mut s, "file.export_step", json!({}));
    let (automatic, reply) = step_text(&mut s, "file.export_step", on.clone());
    assert_eq!(automatic, off, "no automatic colour is written");
    assert!(reply["warnings"].to_string().contains("nothing in the design has an identification color"), "{reply}");
    assert!(step_text(&mut s, "file.export", on.clone()).1["warnings"].to_string().contains("identification color"));

    let (grey, green, body) = (Some([1, 2, 3]), Some([0, 255, 0]), Some([9, 9, 9]));
    // Each mark given on top of those before it, and then the colour of the body and of the pocket.
    for (mark, shown, floor) in [
        (json!({"component": assembly, "color": [1, 2, 3]}), grey, grey),
        (json!({"component": part, "color": [0, 255, 0]}), green, green),
        (json!({"feature": pocket, "color": "#ff0000"}), green, RED),
        (json!({"body": "Plate", "color": [9, 9, 9]}), body, RED),
        (json!({"component": assembly, "color": [1, 2, 3], "uniform": true}), grey, grey),
    ] {
        let name = s.world_state().unwrap().bodies[0].name.clone();
        let mark = if mark.get("body").is_some() { json!({"body": name, "color": mark["color"]}) } else { mark };
        s.execute("appearance.identification_color", &mark).unwrap();
        let plain = step_text(&mut s, "file.export_step", json!({})).0;
        assert_eq!(plain, off, "{mark}");
        for params in [json!({}), json!({"structure": "products"}), json!({"bodies": [name]})] {
            let mut asked = params.clone();
            asked["identification_colors"] = json!(true);
            let finish = step_text(&mut s, "file.export_step", params.clone()).0;
            let text = step_text(&mut s, "file.export_step", asked).0;
            assert_eq!(shape_records(&text), shape_records(&finish), "{mark} {params}");
            let (read, unmarked) = (read_bodies(&text), read_bodies(&finish));
            assert_eq!(read.len(), if params.get("bodies").is_some() { 1 } else { 2 });
            for (one, before) in read.iter().zip(&unmarked) {
                assert_eq!((&one.name, &one.volume), (&before.name, &before.volume));
                assert_eq!(before.areas(BLUE).len(), before.faces.len());
                assert_eq!(one.color, shown, "{mark} {params}");
                let pocket_faces = one.areas(floor).len();
                assert_eq!(pocket_faces, if floor == shown { one.faces.len() } else { 5 }, "{mark} {params}: {one:?}");
            }
        }
        if mark.get("component") == Some(&json!(part)) {
            assert_eq!(off.matches("MANIFOLD_SOLID_BREP(").count(), 1, "one part, placed twice");
        }
    }
}

/// #45755: a marked face is as see-through as its body, and so is a marked body as its finish.
#[test]
fn identification_colors_in_a_step_file_keep_the_bodys_opacity() {
    let mut s = crate::session();
    let script = json!([
        {"command": "solid.box", "params": {"length": 40, "width": 30, "height": 10, "body_name": "Pane"}},
        {"command": "appearance.assign", "params": {"bodies": ["Pane"], "color": "#124578", "opacity": 0.5}},
        {"command": "solid.hole", "params": {"position": [20, 15, 10], "diameter": 8, "depth": 3}},
    ]);
    run(&mut s, script);
    let hole = s.doc.features.last().unwrap().id;
    for (mark, colours) in [(json!({"feature": hole, "color": "#ff0000"}), 2), (json!({"body": "Pane", "color": "#00ff00"}), 2)] {
        s.execute("appearance.identification_color", &mark).unwrap();
        let (text, _) = step_text(&mut s, "file.export_step", json!({"identification_colors": true}));
        assert_eq!(text.matches("COLOUR_RGB(").count(), colours, "{mark}: {text}");
        let read = step_import(&text).unwrap();
        let paint = read.bodies[0].body.paint().unwrap();
        assert!((paint.opacity - 0.5).abs() < 1e-3, "{paint:?}");
        assert_eq!(paint.faces.len(), 2, "the floor and the wall of the hole");
        assert!(paint.faces.iter().all(|face| (face.opacity - 0.5).abs() < 1e-3 && face.color == [1.0, 0.0, 0.0]), "{paint:?}");
    }
}

/// #45755: a marked face with a see-through look of its own stays as see-through as it was, in the
/// file as in the window and the picture. The mark of a whole body takes the body's opacity.
#[test]
fn a_marked_face_keeps_its_own_opacity_in_a_step_file() {
    for (body, face) in [(1.0, 0.25), (0.5, 1.0)] {
        let mut s = crate::session();
        let script = json!([
            {"command": "solid.box", "params": {"length": 40, "width": 30, "height": 10, "body_name": "Pane"}},
            {"command": "appearance.assign", "params": {"bodies": ["Pane"], "color": "#124578", "opacity": body}},
            {"command": "solid.hole", "params": {"position": [20, 15, 10], "diameter": 8, "depth": 3}},
            {"command": "appearance.assign", "params": {"faces": [[20, 15, 7]], "color": "#00ff00", "opacity": face}},
        ]);
        run(&mut s, script);
        let hole = s.doc.features.iter().rev().find(|f| f.name.contains("Hole")).unwrap().id;
        let opacities = |s: &mut Session| {
            let read = step_import(&step_text(s, "file.export_step", json!({"identification_colors": true})).0).unwrap();
            // A solid body in one colour has no paint beside it.
            let Some(paint) = read.bodies[0].body.paint() else { return (1.0, Vec::new()) };
            let mut faces: Vec<_> = paint.faces.iter().map(|f| (f.color, (f.opacity * 100.0).round() / 100.0)).collect();
            faces.sort_by(|a, b| a.1.total_cmp(&b.1));
            ((paint.opacity * 100.0).round() / 100.0, faces)
        };
        assert_eq!(opacities(&mut s), (body, vec![([0.0, 1.0, 0.0], face)]), "before the mark");
        s.execute("appearance.identification_color", &json!({"feature": hole, "color": "#ff0000"})).unwrap();
        let red = [1.0, 0.0, 0.0];
        let (low, high) = (f32::min(body, face), f32::max(body, face));
        assert_eq!(opacities(&mut s), (body, vec![(red, low), (red, high)]), "the floor {face}, the wall as the body");
        s.execute("appearance.identification_color", &json!({"feature": hole})).unwrap();
        s.execute("appearance.identification_color", &json!({"body": "Pane", "color": "#ff0000"})).unwrap();
        assert_eq!(opacities(&mut s), (body, vec![]), "a marked body");
    }
}

/// #45755: a format or writer without the option refuses it, and no file is written.
#[test]
fn identification_colors_are_refused_where_they_are_not_written() {
    let mut s = crate::session();
    run(&mut s, json!([{"command": "solid.box", "params": {"length": 40, "width": 30, "height": 10}}]));
    for (command, name, more, why) in [
        ("file.export", "a.stl", json!({"identification_colors": true}), "is for STEP"),
        ("file.export", "a.igs", json!({"identification_colors": true}), "is for STEP"),
        ("file.export", "a.step", json!({"identification_colors": true, "writer": "cadmpeg"}), "own STEP writer"),
        ("file.export", "a.step", json!({"identification_colors": "yes"}), "must be true or false"),
        ("file.export_step", "a.step", json!({"identification_colors": 1}), "must be true or false"),
    ] {
        let path = own_path(name);
        let mut params = more.clone();
        params["path"] = json!(path);
        let error = s.execute(command, &params).unwrap_err().to_string();
        assert!(error.contains(why), "{command} {more}: {error}");
        assert!(!std::path::Path::new(&path).exists());
        remove_own(&path);
    }
    let path = own_path("a.stl");
    s.execute("file.export", &json!({"path": path, "identification_colors": false})).unwrap();
    remove_own(&path);
}
