//! Form Loft: two to 32 closed sections of sketch curves or CAD edges become an editable cage
//! that passes through points set on each of them. The Form keeps its first section as its source the way a
//! Form Pipe does, and the further sections with the loft as its generator. Rails, open curves
//! that touch every section, are saved beside the sections, and the cage follows them between
//! the sections.
use super::pipe::{Wording, authoring, install, pick_source, sculpted};
use super::*;
use crate::doc::forms::{Generator, Loft, Pipe, PipeSource};
use solidcraft_feature_forms::{pipe_network::PipeSettings, profile_loft};

const WORDING: Wording = Wording { tool: "Form Loft", made: "a loft", noun: "section", source: "section", purpose: "loft" };
const RAIL_WORDING: Wording = Wording { tool: "Form Loft", made: "a loft", noun: "rail", source: "rail", purpose: "loft" };

fn error(message: impl ToString) -> EngineError {
    EngineError::Other(message.to_string())
}

pub(super) fn create(s: &mut Session, p: &Value) -> Result<Value> {
    let args: params::Loft = parse(p)?;
    let authoring = authoring(s, &WORDING)?;
    let to_author = crate::kernel::affine::inverse(&authoring.frame).map_err(|_| error("the pipe author frame is not invertible"))?;
    let current = s.forms_prototype.as_ref();
    let existing = current.and_then(|f| f.pipe.as_deref());
    // The open Form's sections and loft as they are saved, in the author's frame as `authoring`
    // has its source.
    let old = existing.and_then(|pipe| {
        let mut saved = pipe.clone();
        saved.transform_picks(&to_author);
        let sources: Vec<PipeSource> = saved.sections().cloned().collect();
        match saved.generator {
            Some(Generator::Loft(loft)) => Some((sources, loft.settings, loft.rails)),
            _ => None,
        }
    });
    // The rails: each entry names its own sketch or body as a section does, and every separate
    // run of its curves is a rail. Without the list, the open loft keeps the rails it has.
    let rails = match args.rails {
        Some(entries) => {
            profile_loft::check_rails(entries.len()).map_err(error)?;
            let mut rails = Vec::new();
            for (index, entry) in entries.into_iter().enumerate() {
                let number = index + 1;
                let sketch = entry.sketch.is_some() || entry.curves.is_some();
                let body = entry.body.is_some() || entry.edges.is_some();
                if sketch == body || entry.sketch.is_none() && entry.body.is_none() {
                    return Err(error(format!("rail {number}: select one sketch or one body's edges")));
                }
                let rail = pick_source(&authoring, &RAIL_WORDING, entry.sketch, entry.curves, entry.body, entry.edges)
                    .and_then(|rail| Ok(rail.rail_runs(&authoring.state)?))
                    .map_err(|e| error(format!("rail {number}: {e}")))?;
                rails.extend(rail);
            }
            profile_loft::check_rails(rails.len()).map_err(error)?;
            rails
        }
        None => old.as_ref().map(|(_, _, rails)| rails.clone()).unwrap_or_default(),
    };
    let sections = match args.sections {
        Some(entries) => {
            profile_loft::check_sections(entries.len()).map_err(error)?;
            let mut sections = Vec::new();
            for (index, entry) in entries.into_iter().enumerate() {
                let number = index + 1;
                // Each entry names its own sketch with its curves, or its body with its edges: none
                // falls back on the Form's source.
                let sketch = entry.sketch.is_some() || entry.curves.is_some();
                let body = entry.body.is_some() || entry.edges.is_some();
                if sketch == body || entry.sketch.is_none() && entry.body.is_none() {
                    return Err(error(format!("section {number}: select one sketch or one body's edges")));
                }
                let section = pick_source(&authoring, &WORDING, entry.sketch, entry.curves, entry.body, entry.edges)
                    .map_err(|e| error(format!("section {number}: {e}")))?;
                sections.push(section);
            }
            sections
        }
        None => {
            old.as_ref().map(|(sources, _, _)| sources.clone()).ok_or_else(|| error("select 2 to 32 sketch or CAD edge sections for the loft"))?
        }
    };
    let mut settings = old.as_ref().map(|(_, settings, _)| settings.clone()).unwrap_or_default();
    settings.segments = args.segments.unwrap_or(settings.segments);
    settings.layers = args.layers.unwrap_or(settings.layers);
    settings.corner_angle = args.corner_angle.unwrap_or(settings.corner_angle);
    settings.caps = args.caps.unwrap_or(settings.caps);
    settings.validate().map_err(error)?;
    if let Some(existing) = existing
        && !existing.follow_path
        && !args.regenerate
    {
        let unchanged = old.as_ref().is_some_and(|(sources, old, along)| *old == settings && *sources == sections && *along == rails);
        if unchanged {
            return Ok(current.map_or_else(|| json!({"active":false}), |f| f.inspect()));
        }
        return Err(sculpted(existing));
    }
    let mut sections = sections.into_iter();
    let source = sections.next().ok_or_else(|| error("select 2 to 32 sketch or CAD edge sections for the loft"))?;
    let loft = Loft { sections: sections.collect(), rails, settings };
    let pipe = Pipe { source, settings: PipeSettings::default(), follow_path: true, generator: Some(Generator::Loft(loft)) };
    let built = pipe.rebuild(&authoring.model(s))?;
    // The nominal size of the Form: the largest extent of its controls.
    let size = cad_geom::cage_profile::largest_extent(&built.cage.points);
    install(s, &authoring.frame, pipe, built, size.max(0.1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::forms::Definition;
    use solidcraft_kernel::api::Vec3;

    fn measured(s: &mut Session) -> Value {
        s.execute("inspect.measure", &json!({})).unwrap()
    }
    fn open_form(s: &Session) -> Definition {
        s.forms_prototype.as_ref().unwrap().definition()
    }
    fn follows(s: &Session) -> bool {
        s.forms_prototype.as_ref().unwrap().pipe.as_ref().unwrap().follow_path
    }
    /// A finished sketch named `name` on the XY plane raised by `offset` that holds what `draw`
    /// draws: its feature id.
    fn sketched(s: &mut Session, offset: Value, name: &str, draw: &[(&str, Value)]) -> u64 {
        s.execute("sketch.create", &json!({"plane":"XY","offset":offset,"name":name})).unwrap();
        for (command, request) in draw {
            s.execute(command, request).unwrap_or_else(|error| panic!("{command}: {error}"));
        }
        s.execute("sketch.finish", &json!({})).unwrap();
        s.doc.find_feature(name).unwrap().id
    }
    /// The volume and the area of the one body of the design, which is closed.
    fn closed(s: &mut Session) -> (f64, f64) {
        let m = measured(s);
        assert_eq!(m["bodies"][0]["closed"], true, "{m}");
        (m["total"]["volume_mm3"].as_f64().unwrap(), m["bodies"][0]["area_mm2"].as_f64().unwrap())
    }

    /// A 40 mm square about the origin of XY in "Base", and 30 mm up a square from the origin
    /// whose side is the parameter `top`, 20 mm, in "Top".
    fn squares(s: &mut Session) -> (u64, u64) {
        s.execute("parameters.change", &json!({"name":"top","expression":"20 mm"})).unwrap();
        let base = sketched(s, json!(0), "Base", &[("sketch.rectangle.two_point", json!({"p0":[-20,-20],"p1":[20,20]}))]);
        s.execute("sketch.create", &json!({"plane":"XY","offset":30,"name":"Top"})).unwrap();
        let r = s.execute("sketch.rectangle.two_point", &json!({"p0":[0,0],"p1":[19,19]})).unwrap();
        let lines: Vec<String> = r["curves"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_owned()).collect();
        let active = s.doc.sketch(s.active_sketch.unwrap()).unwrap();
        let solidcraft_sketch::CurveKind::Line { a, .. } = active.curves[0].kind else { panic!("line") };
        let start = active.points[a].id.clone();
        s.execute("sketch.constraint.coincident", &json!({"a":start,"b":"origin"})).unwrap();
        s.execute("sketch.dimension", &json!({"entities":[lines[0]],"value":"top"})).unwrap();
        s.execute("sketch.dimension", &json!({"entities":[lines[1]],"value":"top"})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        (base, s.doc.find_feature("Top").unwrap().id)
    }

    #[test]
    fn form_loft_of_two_sketch_squares_finishes_to_their_frustum_follows_both_sketches_and_reopens() {
        let mut s = Session::default();
        let (base, top) = squares(&mut s);
        let request = json!({"sections":[{"sketch":base},{"sketch":top}]});
        let reply = s.execute("form.loft", &request).unwrap();
        let generator = &reply["pipe"]["generator"]["loft"];
        assert_eq!(generator["settings"], json!({"segments":16,"layers":16,"corner_angle":30.0,"caps":true}));
        assert_eq!(generator["sections"][0]["sketch"], top, "{reply}");
        assert_eq!(reply["pipe"]["source"]["sketch"], base);
        assert!(reply["pipe"].get("settings").is_none(), "{reply}");
        assert!(follows(&s));
        // Sixteen segments are four a side on every square. Seventeen rings of 16 and a cap of 4
        // by 4 quads with 3 by 3 controls inside at each end.
        let cage = open_form(&s).cage;
        assert_eq!((cage.points.len(), cage.faces.len()), (17 * 16 + 2 * 9, 16 * 16 + 2 * 16));
        let feature = s.execute("form.prototype.commit", &json!({"name":"Frustum","tolerance":0.01})).unwrap()["feature"].as_u64().unwrap();
        assert!(s.model.result(feature).unwrap().error.is_none());
        // Two sections are joined in straight lines: each side is the flat trapezoid between two
        // parallel sides, and the body the prismatoid 30 / 6 (1600 + 4 x 30^2 + 400) = 28000 mm3.
        // Its sides: two upright 900 mm2 and two leaning (40 + 20) / 2 x sqrt(20^2 + 30^2) =
        // 1081.67 mm2; 5963.3 mm2 with the ends. A fit within 0.01 mm encloses within 0.01 mm
        // times that.
        let (volume, area) = closed(&mut s);
        assert!((volume - 28_000.0).abs() < 0.01 * 5963.3, "{volume}");
        assert!((area - 5963.3).abs() < 1.0, "{area}");
        // Undo takes the finished Form away and redo brings it back.
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(s.model.state().bodies.is_empty());
        s.execute("edit.redo", &json!({})).unwrap();
        assert_eq!(s.model.state().bodies.len(), 1);
        // The Form follows its second sketch: a top square of 30 makes 30 / 6 (1600 + 4 x 35^2 +
        // 900) = 37000 mm3, with 900 + 1600 + 2 x 35 sqrt(10^2 + 30^2) + 2 x 35 sqrt(20^2 + 30^2)
        // = 7237.6 mm2.
        s.execute("parameters.change", &json!({"name":"top","expression":"30 mm"})).unwrap();
        assert!(s.model.result(feature).unwrap().error.is_none());
        let (volume, _) = closed(&mut s);
        assert!((volume - 37_000.0).abs() < 0.01 * 7237.6, "{volume}");
        // The design saves both sections, the first as the source, and reads them back.
        let saved = serde_json::to_value(s.doc.as_ref()).unwrap();
        let record = saved["features"].as_array().unwrap().iter().find(|f| f["id"] == feature).unwrap();
        let pipe = &record["definition"]["pipe"];
        assert_eq!((&pipe["source"]["sketch"], &pipe["generator"]["loft"]["sections"][0]["sketch"]), (&json!(base), &json!(top)), "{pipe}");
        assert!(pipe.get("settings").is_none(), "{pipe}");
        let restored: crate::doc::Document = serde_json::from_value(saved).unwrap();
        assert_eq!(restored.feature(feature).unwrap(), s.doc.feature(feature).unwrap());
        // Edit Form reopens the generated cage, still following both sketches.
        s.execute("form.edit", &json!({"feature":feature})).unwrap();
        assert!(follows(&s));
        let form = s.forms_prototype.as_ref().unwrap();
        assert!(form.control_positions().iter().any(|p| (p.x - 30.0).abs() < 1e-9 && (p.z - 30.0).abs() < 1e-9));
        // Sculpting freezes the cage until it is regenerated on request.
        let p = form.control_positions()[0] + Vec3::Z * -1.0;
        s.execute("form.prototype.set_vertices", &json!({"vertices":[0],"positions":[[p.x,p.y,p.z]]})).unwrap();
        assert!(!follows(&s));
        let sculpted = open_form(&s);
        for (command, request) in [("form.loft", json!({"layers":8})), ("form.extrude", json!({}))] {
            let error = s.execute(command, &request).unwrap_err().to_string();
            assert!(error.contains("changing a sculpted loft requires explicit regeneration from its sections"), "{command}: {error}");
            assert_eq!(open_form(&s), sculpted);
        }
        // The unchanged request is accepted and changes nothing, with or without its sections.
        s.execute("form.loft", &request).unwrap();
        s.execute("form.loft", &json!({})).unwrap();
        assert_eq!(open_form(&s), sculpted);
        s.execute("form.loft", &json!({"layers":8,"regenerate":true})).unwrap();
        assert!(follows(&s));
        assert_eq!(open_form(&s).cage.points.len(), 9 * 16 + 2 * 9);
        s.execute("form.prototype.commit", &json!({"tolerance":0.01})).unwrap();
        let (volume, _) = closed(&mut s);
        assert!((volume - 37_000.0).abs() < 0.01 * 7237.6, "{volume}");
    }

    #[test]
    fn form_loft_previews_rectangles_turned_across_and_refuses_what_it_cannot_pair() {
        let mut s = Session::default();
        let low = sketched(&mut s, json!(0), "Low", &[("sketch.rectangle.two_point", json!({"p0":[-20,-10],"p1":[20,10]}))]);
        let high = sketched(&mut s, json!(30), "High", &[("sketch.rectangle.two_point", json!({"p0":[-10,-20],"p1":[10,20]}))]);
        let round = sketched(&mut s, json!(60), "Round", &[("sketch.circle.center", json!({"center":[0,0],"radius":10,"id":"rim"}))]);
        let before = s.doc.clone();
        s.execute("form.prototype.create", &json!({})).unwrap();
        let primitive = open_form(&s);
        // The panel's preview stages the loft and Cancel restores the primitive.
        let request = json!({"sections":[{"sketch":low},{"sketch":high}],"layers":3});
        s.execute("form.prototype.tool.begin", &json!({})).unwrap();
        s.execute("form.prototype.tool.preview", &json!({"loft":request})).unwrap();
        assert!(matches!(s.forms_prototype.as_ref().unwrap().pipe.as_ref().unwrap().generator, Some(Generator::Loft(_))));
        s.execute("form.prototype.tool.cancel", &json!({})).unwrap();
        assert_eq!(open_form(&s), primitive);
        assert!(std::sync::Arc::ptr_eq(&before, &s.doc), "a preview leaves the document alone");
        // A 40 by 20 rectangle to a 20 by 40 one 30 mm up: corner to corner, the middle section
        // is 30 by 30 and the sides flat, 30 / 6 (800 + 4 x 900 + 800) = 26000 mm3. Its sides
        // lean in by 10 mm over 30 on the long sides, out by 10 on the short ones: four of
        // 30 x sqrt(10^2 + 30^2) = 948.68 mm2, 5394.7 mm2 with the ends.
        s.execute("form.loft", &request).unwrap();
        s.execute("form.prototype.commit", &json!({"tolerance":0.01})).unwrap();
        let (volume, area) = closed(&mut s);
        assert!((volume - 26_000.0).abs() < 0.01 * 5394.7, "{volume}");
        assert!((area - 5394.7).abs() < 1.0, "{area}");
        let refused = |s: &mut Session, request: Value| {
            let error = s.execute("form.loft", &request).unwrap_err().to_string();
            assert!(s.forms_prototype.is_none(), "{request}");
            error
        };
        // Nothing to loft, one section, an entry naming both or neither, a square and a circle.
        assert!(refused(&mut s, json!({})).contains("select 2 to 32 sketch or CAD edge sections for the loft"));
        assert!(refused(&mut s, json!({"sections":[{"sketch":low}]})).contains("Form Loft joins 2 to 32 sections, and 1 were given"));
        // The count is refused before any entry is read, even one that names nothing.
        assert!(refused(&mut s, json!({"sections":[{"curves":["rim"]}]})).contains("Form Loft joins 2 to 32 sections, and 1 were given"));
        let both = refused(&mut s, json!({"sections":[{"sketch":low},{"sketch":high,"body":"Body 1"}]}));
        assert!(both.contains("section 2: select one sketch or one body's edges"), "{both}");
        let neither = refused(&mut s, json!({"sections":[{"curves":["rim"]},{"sketch":high}]}));
        assert!(neither.contains("section 1: select one sketch or one body's edges"), "{neither}");
        let crossed = refused(&mut s, json!({"sections":[{"sketch":low,"edges":[0]},{"sketch":high}]}));
        assert!(crossed.contains("section 1: select one sketch or one body's edges"), "{crossed}");
        let mixed = refused(&mut s, json!({"sections":[{"sketch":high},{"sketch":round}]}));
        assert!(mixed.contains("section 1 has 4 sharp corners and section 2 has 0"), "{mixed}");
        let missing = refused(&mut s, json!({"sections":[{"sketch":low},{"sketch":999}]}));
        assert!(missing.contains("section 2: the section source sketch is missing"), "{missing}");
        assert!(refused(&mut s, json!({"sections":[{"sketch":low},{"sketch":high}],"layers":0})).contains("3 to 256 segments around the sections"));
        let three = json!({"sections":[{"sketch":low},{"sketch":high},{"sketch":low}],"layers":4});
        assert!(refused(&mut s, three).contains("sections 1 and 3 lie at the same place, and the loft would turn back at section 2"));
        // Rectangles at 0, 90 and 30 mm: the loft would come back down through the one at 90.
        let far = sketched(&mut s, json!(90), "Far", &[("sketch.rectangle.two_point", json!({"p0":[-10,-20],"p1":[10,20]}))]);
        let back = refused(&mut s, json!({"sections":[{"sketch":low},{"sketch":far},{"sketch":high}],"layers":4}));
        assert!(back.contains("the loft would turn back at section 2 and pass through it backwards"), "{back}");
    }

    #[test]
    fn form_loft_takes_the_edges_of_a_body_as_a_section() {
        // The top face of a 20 mm cube at z = 20 and a 20 mm square 30 mm above it: a prism of
        // 20 x 20 x 30 = 12000 mm3 and 2 x 400 + 4 x 600 = 3200 mm2.
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":20,"width":20,"height":20,"body_name":"Support","operation":"new"})).unwrap();
        let mesh = s.model.state().body("Support").unwrap().mesh();
        let on_top = |edge: &Vec<Vec3>| edge.iter().all(|p| (p.z - 20.0).abs() < 1e-8);
        let rim: Vec<usize> = mesh.edges.iter().enumerate().filter(|(_, edge)| on_top(edge)).map(|(index, _)| index).collect();
        assert_eq!(rim.len(), 4);
        let lid = sketched(&mut s, json!(50), "Lid", &[("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[20,20]}))]);
        let reply = s.execute("form.loft", &json!({"sections":[{"body":"Support","edges":rim},{"sketch":lid}],"segments":8,"layers":3})).unwrap();
        assert_eq!(reply["pipe"]["source"]["kind"], "edges", "{reply}");
        let cage = open_form(&s).cage;
        assert!(cage.points.iter().all(|p| p.z > 20.0 - 1e-9 && p.z < 50.0 + 1e-9));
        // Settings not given are the open Form's: eight segments around, now two along, three
        // rings of 8 and a cap of 2 by 2 quads with one control inside at each end.
        s.execute("form.loft", &json!({"layers":2})).unwrap();
        assert_eq!(open_form(&s).cage.points.len(), 3 * 8 + 2);
        s.execute("form.prototype.commit", &json!({"name":"Prism","tolerance":0.01})).unwrap();
        let m = measured(&mut s);
        let prism = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] != "Support").unwrap();
        assert_eq!(prism["closed"], true, "{prism}");
        let volume = prism["volume_mm3"].as_f64().unwrap();
        assert!((volume - 12_000.0).abs() < 0.01 * 3200.0, "{volume}");
    }

    #[test]
    fn form_loft_takes_the_edges_of_a_body_as_rails() {
        // A post of 20 x 20 x 30 mm from the origin, and 20 mm squares on its bottom and on its
        // top as the sections. Its four upright edges lie on the loft's own corners: as rails
        // they leave the loft as it is.
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":20,"width":20,"height":30,"body_name":"Post","operation":"new"})).unwrap();
        let mesh = s.model.state().body("Post").unwrap().mesh();
        let upright = |edge: &Vec<Vec3>| edge.first().zip(edge.last()).is_some_and(|(a, b)| (a.z - b.z).abs() > 29.0);
        let posts: Vec<usize> = mesh.edges.iter().enumerate().filter(|(_, edge)| upright(edge)).map(|(index, _)| index).collect();
        assert_eq!(posts.len(), 4);
        let square = [("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[20,20]}))];
        let (low, high) = (sketched(&mut s, json!(0), "Low", &square), sketched(&mut s, json!(30), "High", &square));
        s.execute("form.loft", &json!({"sections":[{"sketch":low},{"sketch":high}],"segments":8,"layers":2,"caps":false})).unwrap();
        let plain = open_form(&s);
        assert_eq!(plain.cage.points.len(), 3 * 8);
        let near = |a: &Vec3, b: &Vec3| (a.x - b.x).abs().max((a.y - b.y).abs()).max((a.z - b.z).abs()) < 1e-9;
        let same = |s: &Session| open_form(s).cage.points.iter().zip(&plain.cage.points).all(|(a, b)| near(a, b));
        // One edge is one rail, saved as the body's edge.
        let reply = s.execute("form.loft", &json!({"rails":[{"body":"Post","edges":[posts[0]]}]})).unwrap();
        let rails = reply["pipe"]["generator"]["loft"]["rails"].as_array().unwrap().clone();
        assert_eq!(rails.len(), 1, "{reply}");
        assert_eq!((&rails[0]["kind"], &rails[0]["body"]), (&json!("edges"), &json!("Post")), "{reply}");
        assert_eq!(rails[0]["edges"].as_array().unwrap().len(), 1, "{reply}");
        assert!(same(&s));
        // The four edges in one entry are four separate runs: four rails of one edge each.
        let reply = s.execute("form.loft", &json!({"rails":[{"body":"Post","edges":posts}]})).unwrap();
        let rails = reply["pipe"]["generator"]["loft"]["rails"].as_array().unwrap().clone();
        assert_eq!(rails.len(), 4, "{reply}");
        assert!(rails.iter().all(|rail| rail["kind"] == "edges" && rail["edges"].as_array().unwrap().len() == 1), "{reply}");
        assert!(same(&s));
        // All the body's edges are no rail: three of them meet in every corner. The loft keeps
        // its four rails.
        let before = open_form(&s);
        let error = s.execute("form.loft", &json!({"rails":[{"body":"Post"}]})).unwrap_err().to_string();
        assert!(error.contains("rail 1: a Form Loft rail is one open curve, and 3 ends of these curves meet in one point"), "{error}");
        assert_eq!(open_form(&s), before);
    }

    /// Circles of radius 10 about the origin in "Low" on XY and in "High" 30 mm above it, and
    /// "Side" on YZ, whose x is Y and whose y is Z: the arc "bow" from (0, 10, 0) by (0, 12, 15)
    /// to (0, 10, 30), then the line "back" from (0, -10, 0) to (0, -10, 30).
    fn tube_and_side(s: &mut Session) -> (u64, u64, u64) {
        let circle = [("sketch.circle.center", json!({"center":[0,0],"radius":10,"id":"rim"}))];
        let (low, high) = (sketched(s, json!(0), "Low", &circle), sketched(s, json!(30), "High", &circle));
        s.execute("sketch.create", &json!({"plane":"YZ","name":"Side"})).unwrap();
        s.execute("sketch.arc.three_point", &json!({"start":[10,0],"end":[10,30],"through":[12,15],"id":"bow"})).unwrap();
        s.execute("sketch.line", &json!({"points":[[-10,0],[-10,30]]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        (low, high, s.doc.find_feature("Side").unwrap().id)
    }
    /// How far along Y the surface of the open tube `cage` of 16 columns reaches at the controls
    /// of its ring `ring`: the least and the most. The surface at a control of a regular grid is
    /// 16 of the control, 4 of each of the four beside it and 1 of each of the four across its
    /// faces, over 36.
    fn reach_y(cage: &solidcraft_feature_forms::Cage, ring: usize) -> [f64; 2] {
        let at = |ring: usize, station: usize| cage.points[ring * 16 + station % 16];
        let on = |station: usize| {
            let (r, s) = (ring, station + 16);
            let beside = at(r, s - 1) + at(r, s + 1) + at(r - 1, s) + at(r + 1, s);
            let across = at(r - 1, s - 1) + at(r - 1, s + 1) + at(r + 1, s - 1) + at(r + 1, s + 1);
            (at(r, s) * 16.0 + beside * 4.0 + across) * (1.0 / 36.0)
        };
        (0..16).map(|station| on(station).y).fold([f64::MAX, f64::MIN], |[low, high], y| [low.min(y), high.max(y)])
    }

    #[test]
    fn form_loft_follows_its_rails_between_the_sections_and_keeps_them_through_undo_and_reopen() {
        let mut s = Session::default();
        let (low, high, side) = tube_and_side(&mut s);
        // Without rails the tube reaches 10 to both sides half-way up, at its ring 8 of 16.
        let reply = s.execute("form.loft", &json!({"sections":[{"sketch":low},{"sketch":high}],"caps":false})).unwrap();
        assert!(reply["pipe"]["generator"]["loft"].get("rails").is_none(), "{reply}");
        let plain = open_form(&s);
        assert_eq!(plain.cage.points.len(), 17 * 16);
        // A sketch gives its circles and arcs as chords, so the reaches are held to a thousandth.
        let [least, most] = reach_y(&plain.cage, 8);
        assert!((least + 10.0).abs() < 1e-3 && (most - 10.0).abs() < 1e-3, "{least} {most}");
        // The whole side sketch as rails: its two runs are two rails, in the order they were
        // drawn. The surface passes through the bow at (0, 12, 15) and stays on the back line.
        let reply = s.execute("form.loft", &json!({"rails":[{"sketch":side}]})).unwrap();
        let line = s.doc.sketch(side).unwrap().curves[1].id.clone();
        let rails = json!([{"kind":"sketch","sketch":side,"curves":["bow"]},{"kind":"sketch","sketch":side,"curves":[line]}]);
        assert_eq!(reply["pipe"]["generator"]["loft"]["rails"], rails, "{reply}");
        assert_eq!(reply["pipe"]["generator"]["loft"]["sections"][0]["sketch"], high, "{reply}");
        let [least, most] = reach_y(&open_form(&s).cage, 8);
        assert!((least + 10.0).abs() < 1e-3 && (most - 12.0).abs() < 1e-3, "{least} {most}");
        // Settings alone keep the rails: with eight segments along, the ring half-way up is the
        // fourth.
        let reply = s.execute("form.loft", &json!({"layers":8})).unwrap();
        assert_eq!(reply["pipe"]["generator"]["loft"]["rails"], rails, "{reply}");
        let [least, most] = reach_y(&open_form(&s).cage, 4);
        assert!((least + 10.0).abs() < 1e-3 && (most - 12.0).abs() < 1e-3, "{least} {most}");
        // An empty list takes them away, and the loft is the one without rails, to the bit.
        let reply = s.execute("form.loft", &json!({"rails":[],"layers":16})).unwrap();
        assert!(reply["pipe"]["generator"]["loft"].get("rails").is_none(), "{reply}");
        assert_eq!(open_form(&s), plain);
        // What a rail is refused for leaves the open loft as it is.
        let refused = |s: &mut Session, rails: Value| {
            let error = s.execute("form.loft", &json!({"rails":rails})).unwrap_err().to_string();
            assert_eq!(open_form(s), plain, "{rails}");
            error
        };
        let both = refused(&mut s, json!([{"sketch":side,"body":"Body 1"}]));
        assert!(both.contains("rail 1: select one sketch or one body's edges"), "{both}");
        let neither = refused(&mut s, json!([{"sketch":side,"curves":["bow"]},{"curves":["bow"]}]));
        assert!(neither.contains("rail 2: select one sketch or one body's edges"), "{neither}");
        let missing = refused(&mut s, json!([{"sketch":999}]));
        assert!(missing.contains("rail 1: the rail source sketch is missing"), "{missing}");
        let nine = refused(&mut s, json!(vec![json!({"sketch":side,"curves":["bow"]}); 9]));
        assert!(nine.contains("Form Loft follows at most 8 rails, and 9 were given"), "{nine}");
        // Five entries of two runs each are ten rails.
        let ten = refused(&mut s, json!(vec![json!({"sketch":side}); 5]));
        assert!(ten.contains("Form Loft follows at most 8 rails, and 10 were given"), "{ten}");
        // A section is a closed loop and no rail, and the same rail twice lies on itself.
        let closed = refused(&mut s, json!([{"sketch":low}]));
        assert!(closed.contains("rail 1 closes on itself"), "{closed}");
        let twice = refused(&mut s, json!([{"sketch":side,"curves":["bow"]},{"sketch":side,"curves":["bow"]}]));
        assert!(twice.contains("rails 1 and 2 lie less than one segment apart around the loft"), "{twice}");
        // A line 1 mm outside both circles misses them by that, or a thousandth more where the
        // circle's chord lies inside it.
        s.execute("sketch.create", &json!({"plane":"YZ","name":"Off"})).unwrap();
        s.execute("sketch.line", &json!({"points":[[11,0],[11,30]]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        let off = s.doc.find_feature("Off").unwrap().id;
        let misses = refused(&mut s, json!([{"sketch":off}]));
        assert!(
            misses.contains("rail 1 passes section 1 at 1.00")
                && misses.contains(" mm from its outline: a rail touches every section, within 0.01 mm"),
            "{misses}"
        );
        // The bow alone, by its curve, on a loft with closed ends: finished, the body reaches 12
        // along +Y where the bow is and 10 along -Y, within the fit of 0.01.
        let bow = json!([{"sketch":side,"curves":["bow"]}]);
        s.execute("form.loft", &json!({"rails":bow,"caps":true})).unwrap();
        let feature = s.execute("form.prototype.commit", &json!({"name":"Hull","tolerance":0.01})).unwrap()["feature"].as_u64().unwrap();
        assert!(s.model.result(feature).unwrap().error.is_none());
        let bounds = |s: &Session| s.model.state().bodies[0].body.exact_bounds().unwrap();
        let reach = bounds(&s);
        assert!((reach.max.y - 12.0).abs() < 0.02 && (reach.min.y + 10.0).abs() < 0.02, "{reach:?}");
        assert!(reach.min.z.abs() < 0.02 && (reach.max.z - 30.0).abs() < 0.02, "{reach:?}");
        // Undo takes the finished Form away and redo brings it back with its rail.
        let finished = s.doc.feature(feature).unwrap().clone();
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(s.model.state().bodies.is_empty());
        s.execute("edit.redo", &json!({})).unwrap();
        assert_eq!(s.doc.feature(feature).unwrap(), &finished);
        assert!((bounds(&s).max.y - 12.0).abs() < 0.02);
        // The design saves the rail beside the sections and reads it back.
        let saved = serde_json::to_value(s.doc.as_ref()).unwrap();
        let record = saved["features"].as_array().unwrap().iter().find(|f| f["id"] == feature).unwrap();
        let loft = &record["definition"]["pipe"]["generator"]["loft"];
        assert_eq!(loft["rails"], json!([{"kind":"sketch","sketch":side,"curves":["bow"]}]), "{loft}");
        assert_eq!(loft["sections"], json!([{"kind":"sketch","sketch":high,"curves":["rim"]}]), "{loft}");
        let restored: crate::doc::Document = serde_json::from_value(saved).unwrap();
        assert_eq!(restored.feature(feature).unwrap(), s.doc.feature(feature).unwrap());
        // Edit Form reopens the loft with its rail, still following its sketches.
        s.execute("form.edit", &json!({"feature":feature})).unwrap();
        assert!(follows(&s));
        assert_eq!(s.forms_prototype.as_ref().unwrap().pipe.as_ref().unwrap().rails().len(), 1);
        // Sculpted, it keeps its cage against other rails until it is regenerated on request; the
        // rails it has are no change.
        let p = s.forms_prototype.as_ref().unwrap().control_positions()[0] + Vec3::Z * -1.0;
        s.execute("form.prototype.set_vertices", &json!({"vertices":[0],"positions":[[p.x,p.y,p.z]]})).unwrap();
        assert!(!follows(&s));
        let sculpted = open_form(&s);
        let error = s.execute("form.loft", &json!({"rails":[]})).unwrap_err().to_string();
        assert!(error.contains("changing a sculpted loft requires explicit regeneration from its sections"), "{error}");
        s.execute("form.loft", &json!({"rails":bow})).unwrap();
        assert_eq!(open_form(&s), sculpted);
        // Frozen points go with the rails the loft was frozen on: regenerated along the same
        // rail it keeps the point and does not follow, without the rail it follows again.
        s.execute("form.loft", &json!({"regenerate":true})).unwrap();
        s.execute("form.prototype.freeze", &json!({"vertices":[0]})).unwrap();
        s.execute("form.loft", &json!({"rails":bow,"regenerate":true})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().frozen.iter().copied().collect::<Vec<_>>(), [0]);
        assert!(!follows(&s));
        s.execute("form.loft", &json!({"rails":[],"regenerate":true})).unwrap();
        assert!(s.forms_prototype.as_ref().unwrap().frozen.is_empty());
        assert!(follows(&s));
    }

    #[test]
    fn a_loft_keeps_frozen_points_only_while_it_keeps_every_section() {
        let mut s = Session::default();
        let square = |s: &mut Session, offset: f64, name: &str, half: f64| {
            sketched(s, json!(offset), name, &[("sketch.rectangle.two_point", json!({"p0":[-half,-half],"p1":[half,half]}))])
        };
        let (a, b, c, d) =
            (square(&mut s, 0.0, "A", 20.0), square(&mut s, 10.0, "B", 15.0), square(&mut s, 30.0, "C", 10.0), square(&mut s, 30.0, "D", 5.0));
        let e = square(&mut s, 0.0, "E", 25.0);
        let sections = |ids: &[u64]| json!(ids.iter().map(|id| json!({"sketch":id})).collect::<Vec<_>>());
        s.execute("form.loft", &json!({"sections":sections(&[a, b, c]),"segments":8,"layers":4})).unwrap();
        s.execute("form.prototype.freeze", &json!({"vertices":[0]})).unwrap();
        assert!(!follows(&s));
        // Regenerated through the same sections it moves nothing, keeps the point and still does
        // not follow.
        s.execute("form.loft", &json!({"sections":sections(&[a, b, c]),"regenerate":true})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().frozen.iter().copied().collect::<Vec<_>>(), [0]);
        assert!(!follows(&s));
        // Another last section is a new source, as another first one is, and one section fewer:
        // no frozen points, and the Form follows its sections again.
        for changed in [&[a, b, d][..], &[e, b, c], &[a, b]] {
            if s.forms_prototype.as_ref().unwrap().frozen.is_empty() {
                s.execute("form.loft", &json!({"sections":sections(&[a, b, c]),"regenerate":true})).unwrap();
                s.execute("form.prototype.freeze", &json!({"vertices":[0]})).unwrap();
            }
            assert!(!follows(&s));
            s.execute("form.loft", &json!({"sections":sections(changed),"regenerate":true})).unwrap();
            assert!(s.forms_prototype.as_ref().unwrap().frozen.is_empty(), "{changed:?}");
            assert!(follows(&s), "{changed:?}");
        }
    }
}
