//! Form Extrude: a closed profile of sketch curves or CAD edges becomes an editable cage. The
//! Form keeps its source the way a Form Pipe does, with the extrusion as its generator.
use super::pipe::{Wording, authoring, install, pick_source, sculpted};
use super::*;
use crate::doc::forms::{Generator, Pipe};
use solidcraft_feature_forms::pipe_network::PipeSettings;

const WORDING: Wording = Wording { tool: "Form Extrude", made: "an extrusion", noun: "profile", source: "profile", purpose: "extrusion" };

pub(super) fn create(s: &mut Session, p: &Value) -> Result<Value> {
    let args: params::Extrude = parse(p)?;
    let authoring = authoring(s, &WORDING)?;
    let current = s.forms_prototype.as_ref();
    let existing = current.and_then(|f| f.pipe.as_deref());
    let source = pick_source(&authoring, &WORDING, args.sketch, args.curves, args.body, args.edges)?;
    let old = existing.and_then(|pipe| match &pipe.generator {
        Some(Generator::Extrude(settings)) => Some(settings),
        _ => None,
    });
    let mut settings = old.cloned().unwrap_or_default();
    settings.distance = args.distance.unwrap_or(settings.distance);
    settings.symmetric = args.symmetric.unwrap_or(settings.symmetric);
    settings.segments = args.segments.unwrap_or(settings.segments);
    settings.layers = args.layers.unwrap_or(settings.layers);
    settings.corner_angle = args.corner_angle.unwrap_or(settings.corner_angle);
    settings.caps = args.caps.unwrap_or(settings.caps);
    settings.validate().map_err(|e| EngineError::Other(e.to_string()))?;
    if let Some(existing) = existing
        && !existing.follow_path
        && !args.regenerate
    {
        if old == Some(&settings) && authoring.old_source.as_ref() == Some(&source) {
            return Ok(current.map_or_else(|| json!({"active":false}), |f| f.inspect()));
        }
        return Err(sculpted(existing));
    }
    let size = settings.distance.abs().max(0.1);
    let pipe = Pipe { source, settings: PipeSettings::default(), follow_path: true, generator: Some(Generator::Extrude(settings)) };
    let built = pipe.rebuild(&authoring.model(s))?;
    install(s, &authoring.frame, pipe, built, size)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::forms::Definition;
    use solidcraft_kernel::api::Vec3;
    use solidcraft_math::det::DetMath;

    /// A rectangle `width` by 30 mm from the origin of the XY plane in the sketch "Plate", its
    /// width driven by the parameter `width`, 40 mm.
    fn plate(s: &mut Session) -> u64 {
        s.execute("parameters.change", &json!({"name":"width","expression":"40 mm"})).unwrap();
        let sketch = s.execute("sketch.create", &json!({"plane":"XY","name":"Plate"})).unwrap()["sketch"].as_u64().unwrap();
        let r = s.execute("sketch.rectangle.two_point", &json!({"p0":[0,0],"p1":[38,29]})).unwrap();
        let lines: Vec<String> = r["curves"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_owned()).collect();
        let active = s.doc.sketch(s.active_sketch.unwrap()).unwrap();
        let solidcraft_sketch::CurveKind::Line { a, .. } = active.curves[0].kind else { panic!("line") };
        let start = active.points[a].id.clone();
        s.execute("sketch.constraint.coincident", &json!({"a":start,"b":"origin"})).unwrap();
        s.execute("sketch.dimension", &json!({"entities":[lines[0]],"value":"width"})).unwrap();
        s.execute("sketch.dimension", &json!({"entities":[lines[1]],"value":30})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        sketch
    }
    fn measured(s: &mut Session) -> Value {
        s.execute("inspect.measure", &json!({})).unwrap()
    }
    fn open_form(s: &Session) -> Definition {
        s.forms_prototype.as_ref().unwrap().definition()
    }
    fn follows(s: &Session) -> bool {
        s.forms_prototype.as_ref().unwrap().pipe.as_ref().unwrap().follow_path
    }

    #[test]
    fn form_extrude_of_a_sketch_rectangle_finishes_to_its_prism_follows_the_sketch_and_reopens() {
        let mut s = Session::default();
        let sketch = plate(&mut s);
        let reply = s.execute("form.extrude", &json!({"sketch":sketch,"distance":20})).unwrap();
        assert_eq!(
            reply["pipe"]["generator"]["extrude"],
            json!({"distance":20.0,"symmetric":false,"segments":16,"layers":2,"corner_angle":30.0,"caps":true})
        );
        assert!(reply["pipe"].get("settings").is_none(), "{reply}");
        assert!(follows(&s));
        // Sixteen segments on sides of 40, 30, 40 and 30 mm are 5, 3, 5 and 3. Three rings of 16
        // and a cap of 5 by 3 quads with 4 by 2 controls inside at each end.
        let cage = open_form(&s).cage;
        assert_eq!((cage.points.len(), cage.faces.len()), (3 * 16 + 2 * 8, 2 * 16 + 2 * 15));
        let feature = s.execute("form.prototype.commit", &json!({"name":"Plate form","tolerance":0.01})).unwrap()["feature"].as_u64().unwrap();
        assert!(s.model.result(feature).unwrap().error.is_none());
        // The prism 40 x 30 x 20. A surface within the 0.01 mm fit of it encloses a volume within
        // 0.01 mm times its area, 2 (40 x 30) + 2 (40 + 30) 20 = 5200 mm2.
        let m = measured(&mut s);
        assert_eq!(m["bodies"][0]["closed"], true, "{m}");
        let volume = m["total"]["volume_mm3"].as_f64().unwrap();
        assert!((volume - 24_000.0).abs() < 0.01 * 5200.0, "{volume}");
        let bbox = &m["bodies"][0]["bbox"];
        for (axis, [low, high]) in [[0.0, 40.0], [0.0, 30.0], [0.0, 20.0]].into_iter().enumerate() {
            // A positive distance goes along the sketch plane's normal, +Z, from the sketch.
            assert!((bbox["min"][axis].as_f64().unwrap() - low).abs() < 0.02 && (bbox["max"][axis].as_f64().unwrap() - high).abs() < 0.02, "{bbox}");
        }
        // Undo takes the finished Form away and redo brings it back.
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(s.model.state().bodies.is_empty());
        s.execute("edit.redo", &json!({})).unwrap();
        assert_eq!(s.model.state().bodies.len(), 1);
        // The Form follows its sketch: a wider rectangle rebuilds the saved feature to 50 x 30 x 20.
        s.execute("parameters.change", &json!({"name":"width","expression":"50 mm"})).unwrap();
        assert!(s.model.result(feature).unwrap().error.is_none());
        let volume = measured(&mut s)["total"]["volume_mm3"].as_f64().unwrap();
        assert!((volume - 30_000.0).abs() < 0.01 * 6200.0, "{volume}");
        // The design saves the generator beside the source, with no pipe settings, and reads it back.
        let saved = serde_json::to_value(s.doc.as_ref()).unwrap();
        let record = saved["features"].as_array().unwrap().iter().find(|f| f["id"] == feature).unwrap();
        let pipe = &record["definition"]["pipe"];
        assert_eq!(pipe["generator"]["extrude"]["distance"], 20.0, "{record}");
        assert!(pipe.get("settings").is_none(), "{pipe}");
        let restored: crate::doc::Document = serde_json::from_value(saved).unwrap();
        assert_eq!(restored.feature(feature).unwrap(), s.doc.feature(feature).unwrap());
        // Edit Form reopens the generated cage, still following the sketch.
        s.execute("form.edit", &json!({"feature":feature})).unwrap();
        assert!(follows(&s));
        let form = s.forms_prototype.as_ref().unwrap();
        assert!(form.control_positions().iter().any(|p| (p.x - 50.0).abs() < 1e-9));
        // Sculpting freezes the cage until it is regenerated on request; undo lets it follow again.
        let p = form.control_positions()[0] + Vec3::Z * -1.0;
        s.execute("form.prototype.set_vertices", &json!({"vertices":[0],"positions":[[p.x,p.y,p.z]]})).unwrap();
        assert!(!follows(&s));
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert!(follows(&s));
        s.execute("form.prototype.redo", &json!({})).unwrap();
        let sculpted = open_form(&s);
        for (command, request) in [("form.extrude", json!({"distance":25})), ("form.pipe", json!({}))] {
            let error = s.execute(command, &request).unwrap_err().to_string();
            assert!(error.contains("changing a sculpted extrusion requires explicit regeneration from its profile"), "{command}: {error}");
            assert_eq!(open_form(&s), sculpted);
        }
        // The unchanged request is accepted and changes nothing.
        s.execute("form.extrude", &json!({"sketch":sketch,"distance":20})).unwrap();
        assert_eq!(open_form(&s), sculpted);
        s.execute("form.extrude", &json!({"distance":25,"regenerate":true})).unwrap();
        assert!(follows(&s));
        s.execute("form.prototype.commit", &json!({"tolerance":0.01})).unwrap();
        // 50 x 30 x 25, with 0.01 mm on 2 (50 x 30) + 2 (50 + 30) 25 = 7000 mm2.
        let volume = measured(&mut s)["total"]["volume_mm3"].as_f64().unwrap();
        assert!((volume - 37_500.0).abs() < 0.01 * 7000.0, "{volume}");
    }

    /// A Form that follows its profile keeps what the card chose Finish to make when it is
    /// extruded again; a Form the extrusion replaces starts with no choice, as a new one does.
    #[test]
    fn form_extrude_keeps_the_chosen_result_of_the_form_it_extrudes_again() {
        use crate::doc::forms::FormResult;
        let mut s = Session::default();
        let sketch = plate(&mut s);
        s.execute("form.extrude", &json!({"sketch":sketch,"distance":20})).unwrap();
        s.execute("form.prototype.finish_options", &json!({"result":"surface"})).unwrap();
        let reply = s.execute("form.extrude", &json!({"distance":25})).unwrap();
        assert_eq!(reply["result"], "surface", "{reply}");
        assert_eq!(s.forms_prototype.as_ref().unwrap().result, Some(FormResult::Surface));
        // A primitive set to make a solid is replaced by the extrusion, which has no choice yet.
        let mut s = Session::default();
        let sketch = plate(&mut s);
        let solid = json!({"primitive":"box","dimensions":[10,10,10],"segments":[1,1,1],"levels":0,"result":"solid"});
        s.execute("form.prototype.create", &solid).unwrap();
        let reply = s.execute("form.extrude", &json!({"sketch":sketch,"distance":20})).unwrap();
        assert!(reply["result"].is_null(), "{reply}");
    }

    #[test]
    fn form_extrude_previews_a_circle_to_both_sides_and_leaves_open_ends_open() {
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane":"XZ","name":"Disc"})).unwrap();
        s.execute("sketch.circle.center", &json!({"center":[0,0],"radius":10,"id":"rim"})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        let sketch = s.doc.find_feature("Disc").unwrap().id;
        let before = s.doc.clone();
        s.execute("form.prototype.create", &json!({})).unwrap();
        let primitive = open_form(&s);
        assert!(s.execute("form.extrude", &json!({"sketch":"Disc"})).is_err(), "a sketch is named by its feature id");
        // The panel's preview stages the extrusion and Cancel restores the primitive.
        let request = json!({"sketch":sketch,"distance":10,"symmetric":true,"layers":1});
        s.execute("form.prototype.tool.begin", &json!({})).unwrap();
        s.execute("form.prototype.tool.preview", &json!({"extrude":request})).unwrap();
        assert!(s.forms_prototype.as_ref().unwrap().pipe.as_ref().unwrap().generator.is_some());
        s.execute("form.prototype.tool.cancel", &json!({})).unwrap();
        assert_eq!(open_form(&s), primitive);
        assert!(std::sync::Arc::ptr_eq(&before, &s.doc), "a preview leaves the document alone");
        s.execute("form.extrude", &request).unwrap();
        // Two rings of 16 and a cap of 4 by 4 quads with 3 by 3 controls inside at each end.
        let cage = open_form(&s).cage;
        assert_eq!((cage.points.len(), cage.faces.len()), (2 * 16 + 2 * 9, 16 + 2 * 16));
        s.execute("form.prototype.commit", &json!({"tolerance":0.01})).unwrap();
        let m = measured(&mut s);
        assert_eq!(m["bodies"][0]["closed"], true, "{m}");
        // A cylinder of radius 10 and height 10. The curve through sixteen points of the circle
        // stays within 0.001 mm of it, and the CAD fit within 0.01 mm: 0.011 mm on the surface of
        // 2 x 100 pi + 20 pi x 10 mm2.
        let pi = std::f64::consts::PI;
        let volume = m["total"]["volume_mm3"].as_f64().unwrap();
        assert!((volume - 1000.0 * pi).abs() < 0.011 * 400.0 * pi, "{volume}");
        // Half of the distance to each side of the sketch plane XZ.
        let bbox = &m["bodies"][0]["bbox"];
        assert!((bbox["min"][1].as_f64().unwrap() + 5.0).abs() < 0.02 && (bbox["max"][1].as_f64().unwrap() - 5.0).abs() < 0.02, "{bbox}");

        // Open ends: the sides of the 40 x 30 rectangle alone, a sheet of 140 mm x 10 mm.
        let mut s = Session::default();
        let sketch = plate(&mut s);
        s.execute("form.extrude", &json!({"sketch":sketch,"distance":10,"segments":14,"caps":false})).unwrap();
        s.execute("form.prototype.commit", &json!({"tolerance":0.01})).unwrap();
        let m = measured(&mut s);
        assert_eq!(m["bodies"][0]["closed"], false, "{m}");
        assert!((m["bodies"][0]["area_mm2"].as_f64().unwrap() - 1400.0).abs() < 0.01 * 300.0, "{m}");
    }

    #[test]
    fn form_extrude_refuses_what_is_not_one_closed_profile_and_takes_cad_edges() {
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane":"XY","name":"Shapes"})).unwrap();
        s.execute("sketch.line", &json!({"points":[[0,0],[20,0],[20,10]]})).unwrap();
        s.execute("sketch.circle.center", &json!({"center":[50,0],"radius":10,"id":"outer"})).unwrap();
        s.execute("sketch.circle.center", &json!({"center":[50,0],"radius":4,"id":"inner"})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        let sketch = s.doc.find_feature("Shapes").unwrap().id;
        let lines: Vec<String> = {
            let solved = s.model.state().sketches.iter().find(|solved| solved.feature == sketch).unwrap().clone();
            solved
                .sketch
                .curves
                .iter()
                .filter(|curve| matches!(curve.kind, solidcraft_sketch::CurveKind::Line { .. }))
                .map(|curve| curve.id.clone())
                .collect()
        };
        assert_eq!(lines.len(), 2);
        let refused = |s: &mut Session, request: Value| {
            let error = s.execute("form.extrude", &request).unwrap_err().to_string();
            assert!(s.forms_prototype.is_none(), "{request}");
            error
        };
        // Two lines that meet in a corner leave the profile open.
        assert!(refused(&mut s, json!({"sketch":sketch,"curves":lines})).contains("leave it open"));
        // A circle inside another is two loops, and so is everything in the sketch.
        assert!(refused(&mut s, json!({"sketch":sketch,"curves":["outer","inner"]})).contains("2 separate runs"));
        assert!(refused(&mut s, json!({"sketch":sketch})).contains("3 separate runs"));
        assert!(refused(&mut s, json!({})).contains("select a sketch or CAD edge profile for the extrusion"));
        assert!(refused(&mut s, json!({"curves":["outer"]})).contains("select a profile source before its curves or edges"));
        for wrong in [
            json!({"distance":0}),
            json!({"distance":1e9}),
            json!({"segments":2}),
            json!({"segments":257}),
            json!({"layers":0}),
            json!({"layers":65}),
            json!({"corner_angle":0}),
        ] {
            let mut request = json!({"sketch":sketch,"curves":["outer"]});
            request.as_object_mut().unwrap().extend(wrong.as_object().unwrap().clone());
            assert!(refused(&mut s, request).contains("0.001 to 10000 mm"));
        }
        // The outer circle alone is a profile.
        s.execute("form.extrude", &json!({"sketch":sketch,"curves":["outer"]})).unwrap();
        s.execute("form.prototype.close", &json!({})).unwrap();

        // CAD edges: the top outline of a 20 mm cube, which goes along that outline's own normal.
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":20,"width":20,"height":20,"body_name":"Support","operation":"new"})).unwrap();
        let mesh = s.model.state().body("Support").unwrap().mesh();
        let top: Vec<_> = mesh
            .edges
            .iter()
            .enumerate()
            .filter(|(_, e)| e.first().is_some_and(|p| (p.z - 20.0).abs() < 1e-8) && e.last().is_some_and(|p| (p.z - 20.0).abs() < 1e-8))
            .map(|(i, _)| i)
            .collect();
        assert_eq!(top.len(), 4);
        assert!(refused(&mut s, json!({"body":"Support","edges":top,"sketch":1})).contains("select one sketch profile or one body's edges"));
        // All twelve edges of the cube branch at every corner.
        assert!(refused(&mut s, json!({"body":"Support"})).contains("3 ends of these curves meet in one point"));
        s.execute("form.extrude", &json!({"body":"Support","edges":top,"distance":5,"segments":8,"layers":1})).unwrap();
        s.execute("form.prototype.commit", &json!({"name":"Cap","tolerance":0.01})).unwrap();
        let m = measured(&mut s);
        let cap = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] != "Support").unwrap();
        // 20 x 20 x 5, with 0.01 mm on its 2 x 400 + 80 x 5 = 1200 mm2, from the cube's top face.
        assert!((cap["volume_mm3"].as_f64().unwrap() - 2000.0).abs() < 0.01 * 1200.0, "{cap}");
        let z = [cap["bbox"]["min"][2].as_f64().unwrap(), cap["bbox"]["max"][2].as_f64().unwrap()];
        assert!(z.iter().any(|z| (z - 20.0).abs() < 0.02) && (z[1] - z[0] - 5.0).abs() < 0.02, "{z:?}");
    }

    /// A sketch named Profile on the XY plane that holds what `draw` draws, finished: its feature id.
    fn profile(s: &mut Session, draw: &[(&str, Value)]) -> u64 {
        s.execute("sketch.create", &json!({"plane":"XY","name":"Profile"})).unwrap();
        for (command, request) in draw {
            s.execute(command, request).unwrap();
        }
        s.execute("sketch.finish", &json!({})).unwrap();
        s.doc.find_feature("Profile").unwrap().id
    }
    /// The closed line loop through `corners`.
    fn outline(corners: &[[f64; 2]]) -> (&'static str, Value) {
        let points: Vec<_> = corners.iter().chain(corners.first()).collect();
        ("sketch.line", json!({"points":points}))
    }
    /// Where the open Form's surface meets the profile's plane at each control of its first ring
    /// of `segments`: a sixth of the two neighbours and two thirds of the control itself, and at
    /// a sharp column the control.
    fn rim(s: &Session, segments: usize) -> Vec<[f64; 2]> {
        let cage = open_form(s).cage;
        let ring = &cage.points[..segments];
        (0..segments)
            .map(|i| {
                let sharp = cage.edge_creases.iter().any(|crease| crease.edge == [i, i + segments]);
                let smooth = (ring[(i + segments - 1) % segments] + ring[i] * 4.0 + ring[(i + 1) % segments]) / 6.0;
                let p = if sharp { ring[i] } else { smooth };
                [p.x, p.y]
            })
            .collect()
    }
    /// How far a point near the ellipse x2/a2 + y2/b2 = 1 lies from it: what the equation's left
    /// side misses 1 by, over the length of its gradient there.
    fn off_ellipse([x, y]: [f64; 2], a: f64, b: f64) -> f64 {
        let square = |v: f64| v * v;
        let miss = square(x / a) + square(y / b) - 1.0;
        miss.abs() / (2.0 * (square(x / (a * a)) + square(y / (b * b))).sqrt())
    }
    fn worst(distances: impl Iterator<Item = f64>) -> f64 {
        distances.fold(0.0, f64::max)
    }

    #[test]
    fn form_extrude_follows_a_sketch_ellipse_as_closely_as_the_same_ellipse_as_a_cad_edge() {
        let mut s = Session::default();
        let sketch = profile(&mut s, &[("sketch.ellipse", json!({"center":[0,0],"major":[200,0],"minor_radius":120}))]);
        let settings = json!({"distance":10,"segments":64,"layers":1,"caps":false});
        let extrude = |s: &mut Session, source: Value| {
            let mut request = settings.clone();
            request.as_object_mut().unwrap().extend(source.as_object().unwrap().clone());
            s.execute("form.extrude", &request).unwrap();
        };
        // The Form's rim passes through 64 points of what was followed. A curve is followed within
        // a quarter of 0.001 mm, which is 0.00025, from a sketch as from an edge. An ellipse has
        // no corner.
        extrude(&mut s, json!({"sketch":sketch}));
        let from_sketch = worst(rim(&s, 64).into_iter().map(|p| off_ellipse(p, 200.0, 120.0)));
        assert!(from_sketch < 0.0003, "{from_sketch}");
        assert!(open_form(&s).cage.edge_creases.is_empty());
        s.execute("form.prototype.close", &json!({})).unwrap();
        // The same ellipse as the bottom rim of a body.
        s.execute("solid.extrude", &json!({"sketch":sketch,"distance":3,"body_name":"Disc"})).unwrap();
        let mesh = s.model.state().body("Disc").unwrap().mesh();
        let bottom: Vec<_> = mesh.edges.iter().enumerate().filter(|(_, e)| e.iter().all(|p| p.z.abs() < 1e-8)).map(|(i, _)| i).collect();
        assert!(!bottom.is_empty());
        extrude(&mut s, json!({"body":"Disc","edges":bottom}));
        let from_edges = worst(rim(&s, 64).into_iter().map(|p| off_ellipse(p, 200.0, 120.0)));
        assert!(from_edges < 0.0003, "{from_edges}");
        assert!(open_form(&s).cage.edge_creases.is_empty());
    }

    #[test]
    fn form_extrude_keeps_a_corner_that_lies_inside_one_cad_edge() {
        // A spline of degree 2 whose knots 1 and 2 are doubled, so that it passes through (25, 6)
        // and (15, 6), closed by three lines and extruded 5 mm. It runs straight on through both
        // points, and the body has it as one edge.
        let folder = tempfile::tempdir().unwrap();
        let path = |name: &str| folder.path().join(name).to_string_lossy().into_owned();
        let mut s = Session::default();
        let spline = json!({"points":[[40,0],[30,12],[25,6],[20,0],[15,6],[10,12],[0,0]],"degree":2,"knots":[0,0,0,1,1,2,2,3,3,3]});
        let sketch = profile(&mut s, &[("sketch.spline.control_knots", spline), ("sketch.line", json!({"points":[[0,0],[0,-20],[40,-20],[40,0]]}))]);
        s.execute("solid.extrude", &json!({"sketch":sketch,"distance":5,"body_name":"B"})).unwrap();
        s.execute("file.export", &json!({"path":path("smooth.step")})).unwrap();
        // The same body with the control (30, 12) at (34, 6): the edge arrives at (25, 6) along
        // (-9, 0) and leaves along (-5, -6), a corner of 50.2 degrees inside it.
        let step = std::fs::read_to_string(path("smooth.step")).unwrap();
        // Test change: scx's STEP writes the spans raised to degree 3 (the same curve), and a whole
        // number as `30.`. A span of controls (40, 0), C, (25, 6) has the inner cubic controls
        // (40, 0) + 2/3 (C - (40, 0)) and (25, 6) + 2/3 (C - (25, 6)): (100/3, 8) and (85/3, 10) for
        // C = (30, 12), (36, 4) and (31, 6) for (34, 6).
        let mut kinked = step.clone();
        for z in ["5.", "0."] {
            for (from, to) in [("33.333333333333336,8.", "36.,4."), ("28.333333333333332,10.", "31.,6.")] {
                let from = format!("({from},{z})");
                assert_eq!(step.matches(&from).count(), 1, "{from} in {step}");
                kinked = kinked.replace(&from, &format!("({to},{z})"));
            }
        }
        std::fs::write(path("kinked.step"), kinked).unwrap();
        for (file, corners) in [("smooth.step", 4), ("kinked.step", 5)] {
            let mut s = Session::default();
            s.execute("file.insert_step", &json!({"path":path(file)})).unwrap();
            let mesh = s.model.state().body("B").unwrap().mesh();
            let bottom: Vec<_> = mesh.edges.iter().enumerate().filter(|(_, e)| e.iter().all(|p| p.z.abs() < 1e-8)).map(|(i, _)| i).collect();
            assert_eq!(bottom.len(), 4, "{file}");
            s.execute("form.extrude", &json!({"body":"B","edges":bottom,"distance":10,"segments":24,"layers":1,"caps":false})).unwrap();
            // Open ends: the sharp edges are the columns at the corners.
            let cage = open_form(&s).cage;
            let sharp: Vec<[f64; 2]> = cage.edge_creases.iter().map(|crease| cage.points[crease.edge[0]]).map(|p| [p.x, p.y]).collect();
            assert_eq!(sharp.len(), corners, "{file}: {sharp:?}");
            let at_the_corner = sharp.iter().any(|[x, y]| (x - 25.0).abs() < 1e-6 && (y - 6.0).abs() < 1e-6);
            assert_eq!(at_the_corner, corners == 5, "{file}: {sharp:?}");
        }
    }

    #[test]
    fn form_extrude_follows_the_curves_of_a_3d_sketch_by_their_exact_forms() {
        // A half disc of radius 10 about (10, 0) at the height 5: a line and an arc.
        let mut s = Session::default();
        s.execute("sketch.create3d", &json!({"name":"Bow"})).unwrap();
        s.execute("sketch.line3d", &json!({"points":[[0,0,5],[20,0,5]]})).unwrap();
        s.execute("sketch.arc3d", &json!({"start":[20,0,5],"through":[10,10,5],"end":[0,0,5]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        let bow = s.doc.find_feature("Bow").unwrap().id;
        s.execute("form.extrude", &json!({"sketch":bow,"distance":10,"segments":24,"layers":1,"caps":false})).unwrap();
        // Its two corners are sharp, and the rim lies on the line or within 0.001 mm of the arc.
        assert_eq!(open_form(&s).cage.edge_creases.len(), 2);
        let off = worst(rim(&s, 24).into_iter().map(|[x, y]| {
            let (dx, dy) = (x - 10.0, y);
            y.abs().min(((dx * dx + dy * dy).sqrt() - 10.0).abs())
        }));
        assert!(off < 0.00101, "{off}");
        assert!(open_form(&s).cage.points[..24].iter().all(|p| (p.z - 5.0).abs() < 1e-9));
        // A spline through three points, closed by a line: the two ends are its corners.
        let mut s = Session::default();
        s.execute("sketch.create3d", &json!({"name":"Arch"})).unwrap();
        s.execute("sketch.spline3d", &json!({"points":[[0,0,0],[20,15,0],[40,0,0]]})).unwrap();
        s.execute("sketch.line3d", &json!({"points":[[40,0,0],[0,0,0]]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        let arch = s.doc.find_feature("Arch").unwrap().id;
        s.execute("form.extrude", &json!({"sketch":arch,"distance":10,"segments":24,"layers":1,"caps":false})).unwrap();
        assert_eq!(open_form(&s).cage.edge_creases.len(), 2);
        // A curve of constant parameter round a cylinder is held as its circle: it extrudes, and
        // the rim lies within 0.001 mm of the circle. The one along the cylinder is a line.
        let mut s = Session::default();
        s.execute("solid.cylinder", &json!({"radius":10,"height":20,"body_name":"Can"})).unwrap();
        s.execute("sketch.create3d", &json!({"name":"Round"})).unwrap();
        let ids: Vec<String> = ["u", "v"]
            .into_iter()
            .map(|direction| {
                s.execute("sketch.isoparametric_curve", &json!({"face":[10,0,10],"direction":direction})).unwrap()["wires"][0]
                    .as_str()
                    .unwrap()
                    .to_owned()
            })
            .collect();
        s.execute("sketch.finish", &json!({})).unwrap();
        let round = s.doc.find_feature("Round").unwrap().id;
        let mut circles = 0;
        for id in ids {
            match s.execute("form.extrude", &json!({"sketch":round,"curves":[id],"distance":10,"segments":24,"layers":1,"caps":false})) {
                Ok(_) => {
                    let off = worst(rim(&s, 24).into_iter().map(|[x, y]| ((x * x + y * y).sqrt() - 10.0).abs()));
                    assert!(off < 0.00101, "{off}");
                    s.execute("form.prototype.close", &json!({})).unwrap();
                    circles += 1;
                }
                Err(error) => assert!(error.to_string().contains("leave it open"), "{id}: {error}"),
            }
        }
        assert_eq!(circles, 1);
        // The outline of the top of a mesh box is known as its points only, and refused by name.
        let folder = tempfile::tempdir().unwrap();
        let stl = folder.path().join("box.stl").to_string_lossy().into_owned();
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":20,"width":10,"height":5})).unwrap();
        s.execute("file.export_stl", &json!({"path":stl})).unwrap();
        let mut s = Session::default();
        s.execute("file.insert_mesh", &json!({"path":stl})).unwrap();
        s.execute("sketch.create3d", &json!({"name":"Traced"})).unwrap();
        let included = s.execute("sketch.include_3d", &json!({"refs":[{"face":[10,5,5]}]})).unwrap();
        let id = included["created"]["wires"][0].as_str().unwrap().to_owned();
        s.execute("sketch.finish", &json!({})).unwrap();
        let traced = s.doc.find_feature("Traced").unwrap().id;
        let error = s.execute("form.extrude", &json!({"sketch":traced,"caps":false})).unwrap_err().to_string();
        assert!(
            error.contains(&format!("the 3D sketch curve `{id}`, which is known only as its points")) && error.contains("select the edges of a body"),
            "{error}"
        );
    }

    #[test]
    fn form_extrude_refuses_a_curve_that_touches_another_part_of_the_profile() {
        // The lower half of the circle of radius 10 about (0, 10 + gap) inside an outline whose
        // side y = 0 passes under it.
        let dipping = |gap: f64| {
            let top = 10.0 + gap;
            let mut s = Session::default();
            let arc = json!({"start":[-10,top],"through":[0,gap],"end":[10,top]});
            let around = json!({"points":[[10,top],[20,top],[20,0],[-20,0],[-20,top],[-10,top]]});
            let sketch = profile(&mut s, &[("sketch.arc.three_point", arc), ("sketch.line", around)]);
            s.execute("form.extrude", &json!({"sketch":sketch,"distance":10,"segments":24,"layers":1,"caps":false}))
                .map(|_| ())
                .map_err(|e| e.to_string())
        };
        // It touches the side at (0, 0), wherever the arc's samples fall.
        assert!(dipping(0.0).unwrap_err().contains("the profile crosses or touches itself"));
        // An arc with its ends 4 mm up, of the circle of radius 14.5 about (0, 14.5), touches the
        // side at (0, 0) too, with other samples.
        let mut s = Session::default();
        let arc = json!({"start":[-10,4],"through":[0,0],"end":[10,4]});
        let around = json!({"points":[[10,4],[20,4],[20,0],[-20,0],[-20,4],[-10,4]]});
        let sketch = profile(&mut s, &[("sketch.arc.three_point", arc), ("sketch.line", around)]);
        let error = s.execute("form.extrude", &json!({"sketch":sketch,"distance":10,"segments":24,"layers":1,"caps":false})).unwrap_err().to_string();
        assert!(error.contains("the profile crosses or touches itself"), "{error}");
        // A hundredth of a millimetre above the side it is clear of it, and a tenth below it
        // crosses it.
        dipping(0.01).unwrap();
        assert!(dipping(-0.1).unwrap_err().contains("the profile crosses or touches itself"));
    }

    #[test]
    fn form_extrude_keeps_a_smooth_profile_smooth_at_every_corner_angle() {
        // An ellipse of 50 x 3 mm, whose ends bend with a radius of 1.5 x 1.5 / 25 = 0.09 mm.
        let mut s = Session::default();
        let sketch = profile(&mut s, &[("sketch.ellipse", json!({"center":[0,0],"major":[25,0],"minor_radius":1.5}))]);
        s.execute("form.extrude", &json!({"sketch":sketch,"distance":10,"segments":48,"layers":1,"caps":false})).unwrap();
        assert_eq!(open_form(&s).cage.edge_creases, []);
        let off = worst(rim(&s, 48).into_iter().map(|p| off_ellipse(p, 25.0, 1.5)));
        assert!(off < 0.00101, "{off}");
        // A circle of radius 1 mm with corners above 5 degrees: closed ends make the two rims of
        // 64 edges sharp, and nothing else.
        let mut s = Session::default();
        let sketch = profile(&mut s, &[("sketch.circle.center", json!({"center":[0,0],"radius":1}))]);
        s.execute("form.extrude", &json!({"sketch":sketch,"distance":10,"segments":64,"layers":1,"corner_angle":5})).unwrap();
        assert_eq!(open_form(&s).cage.edge_creases.len(), 2 * 64);
        // A circle of radius 10 mm at the smallest corner angle.
        let mut s = Session::default();
        let sketch = profile(&mut s, &[("sketch.circle.center", json!({"center":[0,0],"radius":10}))]);
        s.execute("form.extrude", &json!({"sketch":sketch,"distance":10,"segments":200,"layers":1,"corner_angle":1,"caps":false})).unwrap();
        assert_eq!(open_form(&s).cage.edge_creases, []);
        // 200 points of the circle, each within 0.001 mm of it.
        let off = worst(rim(&s, 200).into_iter().map(|[x, y]| ((x * x + y * y).sqrt() - 10.0).abs()));
        assert!(off < 0.00101, "{off}");
    }

    #[test]
    fn form_extrude_follows_a_spline_and_makes_sharp_edges_only_at_its_real_corners() {
        // A closed spline through four points, 200 x 80 mm, without a corner.
        let mut s = Session::default();
        let sketch = profile(&mut s, &[("sketch.spline.fit_point", json!({"points":[[100,0],[0,40],[-100,0],[0,-40]],"periodic":true}))]);
        s.execute("form.extrude", &json!({"sketch":sketch,"distance":10,"segments":48,"layers":1,"corner_angle":5,"caps":false})).unwrap();
        assert_eq!(open_form(&s).cage.edge_creases, []);
        // The rim passes through 48 points within 0.001 mm of the sketch's own exact pieces.
        let pieces = s.model.state().sketches.iter().find(|solved| solved.feature == sketch).unwrap().sketch.exact_segs(0).unwrap();
        let off = worst(rim(&s, 48).into_iter().map(|[x, y]| {
            let p = solidcraft_kernel::api::Vec2::new(x, y);
            pieces.iter().map(|piece| piece.distance_to(p)).fold(f64::MAX, f64::min)
        }));
        assert!(off < 0.00101, "{off}");
        // An open spline whose ends meet at a trailing edge: the one corner, at (100, 0), is the
        // first control of each ring and the only sharp edge.
        let mut s = Session::default();
        let sketch = profile(&mut s, &[("sketch.spline.fit_point", json!({"points":[[100,0],[50,6],[0,0],[50,-6],[100,0]]}))]);
        s.execute("form.extrude", &json!({"sketch":sketch,"distance":10,"segments":24,"layers":1,"caps":false})).unwrap();
        let cage = open_form(&s).cage;
        assert_eq!(cage.edge_creases.iter().map(|crease| crease.edge).collect::<Vec<_>>(), [[0, 24]]);
        assert!(cage.points[0].dist(Vec3::new(100.0, 0.0, 0.0)) < 1e-9);
        // A control point spline of degree 1 is a polyline in one curve: the rectangle 40 x 30
        // has its four corners, 4, 3, 4 and 3 segments of 10 mm apart.
        let mut s = Session::default();
        let sketch = profile(&mut s, &[("sketch.spline.control_point", json!({"points":[[0,0],[40,0],[40,30],[0,30],[0,0]],"degree":1}))]);
        s.execute("form.extrude", &json!({"sketch":sketch,"distance":10,"segments":14,"layers":1,"caps":false})).unwrap();
        let cage = open_form(&s).cage;
        assert_eq!(cage.edge_creases.iter().map(|crease| crease.edge).collect::<Vec<_>>(), [[0, 14], [4, 18], [7, 21], [11, 25]]);
        assert!(cage.points[4].dist(Vec3::new(40.0, 0.0, 0.0)) < 1e-9 && cage.points[11].dist(Vec3::new(0.0, 30.0, 0.0)) < 1e-9);
    }

    #[test]
    fn form_extrude_refuses_a_profile_that_crosses_itself_with_open_and_with_closed_ends() {
        // A bow tie whose sides cross at (120/7, 80/7), a pentagram, and a smooth figure of eight.
        let turn = |k: f64| [20.0 * (0.8 * std::f64::consts::PI * k).det_cos(), 20.0 * (0.8 * std::f64::consts::PI * k).det_sin()];
        let eight: Vec<_> = (0..36)
            .map(|step| {
                let a = f64::from(step * 10).to_radians();
                [40.0 * a.det_cos() + 5.0 * (2.0 * a).det_cos(), 15.0 * (2.0 * a + 20.0_f64.to_radians()).det_sin()]
            })
            .collect();
        for (draw, segments) in [
            (outline(&[[0.0, 0.0], [40.0, 0.0], [0.0, 20.0], [30.0, 20.0]]), 12),
            (outline(&[0.0, 1.0, 2.0, 3.0, 4.0].map(turn)), 20),
            (("sketch.spline.fit_point", json!({"points":eight,"periodic":true})), 32),
        ] {
            let mut s = Session::default();
            let sketch = profile(&mut s, std::slice::from_ref(&draw));
            for caps in [false, true] {
                let error =
                    s.execute("form.extrude", &json!({"sketch":sketch,"distance":10,"segments":segments,"caps":caps})).unwrap_err().to_string();
                assert!(error.contains("the profile crosses or touches itself"), "{draw:?} {caps}: {error}");
                assert!(s.forms_prototype.is_none());
            }
        }
        // An arrowhead whose notch comes within half a millimetre of its sides and touches
        // nowhere: open, it extrudes.
        let mut s = Session::default();
        let sketch = profile(&mut s, &[outline(&[[0.0, 0.0], [40.0, 10.0], [0.0, 20.0], [38.0, 10.0]])]);
        s.execute("form.extrude", &json!({"sketch":sketch,"distance":10,"segments":12,"caps":false})).unwrap();
    }

    #[test]
    fn form_extrude_names_its_limits_and_the_way_out_in_its_own_words() {
        let refused = |s: &mut Session, request: Value| s.execute("form.extrude", &request).unwrap_err().to_string();
        // 256 x 16 and 128 x 64 segments are 4096 and 8192 faces, above the 1875 a Form Extrude makes.
        let mut s = Session::default();
        let sketch = profile(&mut s, &[("sketch.circle.center", json!({"center":[0,0],"radius":10,"id":"rim"}))]);
        for (segments, layers, faces) in [(256, 16, "4096"), (128, 64, "8192")] {
            let error = refused(&mut s, json!({"sketch":sketch,"segments":segments,"layers":layers,"caps":false}));
            assert!(error.contains(&format!("{faces} cage faces")) && error.contains("at most 1875") && error.contains("fewer segments"), "{error}");
        }
        // 125 x 15 = 1875 faces pass.
        s.execute("form.extrude", &json!({"sketch":sketch,"segments":125,"layers":15,"caps":false})).unwrap();
        // A Form that follows a profile has no primitive parameters.
        let error = s.execute("form.prototype.parameters", &json!({"dimensions":[5,5,5]})).unwrap_err().to_string();
        assert!(error.contains("use Extrude settings to regenerate from its source profile"), "{error}");
        s.execute("form.prototype.close", &json!({})).unwrap();
        // A curve that is not in the sketch.
        let error = refused(&mut s, json!({"sketch":sketch,"curves":["rim","gone"]}));
        assert!(error.contains("the profile's curve `gone` is missing from its sketch"), "{error}");
        // An outline of 140 lines.
        let polygon: Vec<_> =
            (0..140).map(|k| f64::from(k) * std::f64::consts::TAU / 140.0).map(|a| [50.0 * a.det_cos(), 50.0 * a.det_sin()]).collect();
        let mut s = Session::default();
        let sketch = profile(&mut s, &[outline(&polygon)]);
        let error = refused(&mut s, json!({"sketch":sketch}));
        assert!(error.contains("at most 128 sketch curves") && error.contains("one spline through its points") && !error.contains("pipe"), "{error}");
        // A 3D sketch: a rectangle of straight lines extrudes.
        let mut s = Session::default();
        s.execute("sketch.create3d", &json!({"name":"Frame"})).unwrap();
        s.execute("sketch.line3d", &json!({"points":[[0,0,5],[40,0,5],[40,30,5],[0,30,5],[0,0,5]]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        let frame = s.doc.find_feature("Frame").unwrap().id;
        s.execute("form.extrude", &json!({"sketch":frame,"distance":10,"segments":14,"layers":1,"caps":false})).unwrap();
        assert_eq!(open_form(&s).cage.edge_creases.len(), 4);
        // A rectangle 150 m from the origin, and eight lines from one point.
        let mut s = Session::default();
        let sketch = profile(&mut s, &[("sketch.rectangle.two_point", json!({"p0":[150_000,0],"p1":[150_040,30]}))]);
        let error = refused(&mut s, json!({"sketch":sketch}));
        assert!(error.contains("lies further than 100000 mm from the origin") && !error.to_lowercase().contains("pipe"), "{error}");
        let star: Vec<_> =
            (0..8).map(|k| f64::from(k) * std::f64::consts::FRAC_PI_4).map(|a| [[0.0, 0.0], [30.0 * a.det_cos(), 30.0 * a.det_sin()]]).collect();
        let lines: Vec<_> = star.iter().map(|ends| ("sketch.line", json!({"points":ends}))).collect();
        let mut s = Session::default();
        let sketch = profile(&mut s, &lines);
        let error = refused(&mut s, json!({"sketch":sketch}));
        assert!(error.contains("one closed loop, and 8 ends of these curves meet in one point") && !error.to_lowercase().contains("pipe"), "{error}");
        // A profile has 32768 points. At a quarter of 0.001 mm a circle of radius 60000 takes
        // 34415 chords, and each of two half circles of radius 55000 takes 16475.
        for curves in [
            vec![("sketch.circle.center", json!({"center":[0,0],"radius":60_000}))],
            vec![
                ("sketch.arc.three_point", json!({"start":[55_000,0],"through":[0,55_000],"end":[-55_000,0]})),
                ("sketch.arc.three_point", json!({"start":[-55_000,0],"through":[0,-55_000],"end":[55_000,0]})),
            ],
        ] {
            let mut s = Session::default();
            let sketch = profile(&mut s, &curves);
            let error = refused(&mut s, json!({"sketch":sketch,"caps":false}));
            assert!(error.contains("takes more than 32768 points") && !error.to_lowercase().contains("pipe"), "{error}");
        }
    }
    // The hexagon of the review of #40246: corners 5.326 mm out, the others at (2.663, 4.612451)
    // and its mirror images, in a slanted plane 12 m from the origin, 22.38 mm long. With eight
    // segments two of its six sides have a point in their middle, where two pieces of that side
    // and two of the end's four meet. Finish takes every piece as a plane of its own, and the
    // planes of two pieces of one face lean 1e-12 to 6e-12 apart, the rounding of coordinates
    // near 8000. At that point of the near end, which stays closed, the offset split the corner
    // at two points that such planes do not fix, and Shell refused the wall: "face 16 and face 21
    // no longer meet at their corner".
    //
    // A click on the far end opens all of it, since its pieces lie on one plane, as picking each
    // of the four does. The hexagon as drawn has 2 (5.326 + 2.663) 4.612451 = 73.697742 mm2, and
    // 0.8 mm inside it corners at (4.4022396, 0) and (2.2011198, 3.812451): 2 (4.4022396 +
    // 2.2011198) 3.812451 = 50.349968 mm2. The wall is 73.697742 x 22.38 - 50.349968 x 21.58 =
    // 1649.355466 - 1086.552309 = 562.803157 mm3.
    #[test]
    fn form_extrude_of_a_hexagon_12_m_out_in_a_slanted_plane_shells_open_at_its_far_end() {
        let origin = [-7883.707245, 3717.445933, -8247.894022];
        let x = [0.6682900640667584, 0.6493308282808826, -0.3629846631935171];
        let y = [0.1666370957109258, 0.34487897660935435, 0.9237372839860434];
        let normal = [x[1] * y[2] - x[2] * y[1], x[2] * y[0] - x[0] * y[2], x[0] * y[1] - x[1] * y[0]];
        // The point (u, v) of the sketch on the far end.
        let on_end = |[u, v]: [f64; 2]| -> [f64; 3] { std::array::from_fn(|k| origin[k] + u * x[k] + v * y[k] + 22.38 * normal[k]) };
        let whole = [[0.1, 0.2], [-0.1, 0.2], [-0.1, -0.2], [0.1, -0.2]];
        for picks in [&whole[..1], &whole[..]] {
            let mut s = Session::default();
            s.execute("sketch.create", &json!({"plane":{"origin":origin,"x_dir":x,"y_dir":y},"name":"W"})).unwrap();
            let corners = [[5.326, 0.0], [2.663, 4.612451], [-2.663, 4.612451], [-5.326, 0.0], [-2.663, -4.612451], [2.663, -4.612451], [5.326, 0.0]];
            s.execute("sketch.line", &json!({"points":corners})).unwrap();
            s.execute("sketch.finish", &json!({})).unwrap();
            let sketch = s.doc.find_feature("W").unwrap().id;
            s.execute("form.extrude", &json!({"sketch":sketch,"distance":22.38,"segments":8})).unwrap();
            s.execute("form.prototype.commit", &json!({"name":"F"})).unwrap();
            let faces: Vec<[f64; 3]> = picks.iter().map(|at| on_end(*at)).collect();
            s.execute("solid.shell", &json!({"thickness":0.8,"faces":faces})).unwrap_or_else(|e| panic!("{} picked: {e}", picks.len()));
            let m = measured(&mut s);
            assert_eq!(m["bodies"][0]["closed"], true, "{m}");
            let volume = m["total"]["volume_mm3"].as_f64().unwrap();
            assert!((volume - 562.803_157).abs() < 1e-3, "{} picked: {volume}", picks.len());
        }
    }
}
