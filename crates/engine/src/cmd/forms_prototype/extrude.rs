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
    let old = existing.and_then(|pipe| pipe.generator.as_ref()).map(|Generator::Extrude(settings)| settings);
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
    let built = pipe.rebuild(&authoring.state)?;
    install(s, &authoring.frame, pipe, built, size)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::forms::Definition;
    use solidcraft_kernel::api::Vec3;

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
        assert!(refused(&mut s, json!({"body":"Support"})).contains("12 separate runs"));
        s.execute("form.extrude", &json!({"body":"Support","edges":top,"distance":5,"segments":8,"layers":1})).unwrap();
        s.execute("form.prototype.commit", &json!({"name":"Cap","tolerance":0.01})).unwrap();
        let m = measured(&mut s);
        let cap = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] != "Support").unwrap();
        // 20 x 20 x 5, with 0.01 mm on its 2 x 400 + 80 x 5 = 1200 mm2, from the cube's top face.
        assert!((cap["volume_mm3"].as_f64().unwrap() - 2000.0).abs() < 0.01 * 1200.0, "{cap}");
        let z = [cap["bbox"]["min"][2].as_f64().unwrap(), cap["bbox"]["max"][2].as_f64().unwrap()];
        assert!(z.iter().any(|z| (z - 20.0).abs() < 0.02) && (z[1] - z[0] - 5.0).abs() < 0.02, "{z:?}");
    }
}
