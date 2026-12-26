//! Form Sweep: a profile of sketch curves or CAD edges carried along a path of sketch curves or
//! CAD edges becomes an editable cage. The Form keeps its source the way a Form Pipe does, with
//! the path and the settings as its generator.
use super::pipe::{Wording, authoring, install, pick_source, sculpted};
use super::*;
use crate::doc::forms::{Generator, Pipe, PipeSource, Sweep};
use solidcraft_feature_forms::pipe_network::PipeSettings;

const WORDING: Wording = Wording { tool: "Form Sweep", made: "a swept Form", noun: "profile", source: "profile", purpose: "sweep" };
const PATH_WORDING: Wording = Wording { tool: "Form Sweep", made: "a swept Form", noun: "path", source: "path", purpose: "sweep" };

fn error(message: &str) -> EngineError {
    EngineError::Other(message.into())
}

/// Whether `a` and `b` name a curve or an edge in common.
fn share_curves(a: &PipeSource, b: &PipeSource) -> bool {
    match (a, b) {
        (PipeSource::Sketch { sketch: m, curves: c }, PipeSource::Sketch { sketch: n, curves: d }) => m == n && c.iter().any(|id| d.contains(id)),
        (PipeSource::Edges { body: m, edges: e }, PipeSource::Edges { body: n, edges: f }) => {
            m == n && e.iter().any(|edge| f.iter().any(|other| other.name == edge.name))
        }
        _ => false,
    }
}

pub(super) fn create(s: &mut Session, p: &Value) -> Result<Value> {
    let args: params::Sweep = parse(p)?;
    let authoring = authoring(s, &WORDING)?;
    let to_author = crate::kernel::affine::inverse(&authoring.frame).map_err(|_| error("the pipe author frame is not invertible"))?;
    let current = s.forms_prototype.as_ref();
    let existing = current.and_then(|f| f.pipe.as_deref());
    let source = pick_source(authoring.source(), &WORDING, args.sketch, args.curves, args.body, args.edges)?;
    // The open Form's sweep as it is saved, in the author's frame as `authoring` has its source.
    let old = existing.and_then(|pipe| {
        let mut saved = pipe.clone();
        saved.transform_picks(&to_author);
        match saved.generator {
            Some(Generator::Sweep(sweep)) => Some(sweep),
            _ => None,
        }
    });
    // A path's curves or edges without their sketch or body are the profile's; with nothing of
    // a path named, the open Form keeps the one it has.
    let in_profile = args.path_sketch.is_none() && args.path_curves.is_some() || args.path_body.is_none() && args.path_edges.is_some();
    let fallback = if in_profile { Some(&source) } else { old.as_ref().map(|sweep| &sweep.path) };
    let path = pick_source((&authoring.state, fallback), &PATH_WORDING, args.path_sketch, args.path_curves, args.path_body, args.path_edges)?;
    if share_curves(&source, &path) {
        return Err(error("the profile and the path share curves: pick the path in another sketch, or list the curves of each"));
    }
    let mut settings = old.as_ref().map(|sweep| sweep.settings.clone()).unwrap_or_default();
    settings.segments = args.segments.unwrap_or(settings.segments);
    settings.along = args.along.unwrap_or(settings.along);
    settings.corner_angle = args.corner_angle.unwrap_or(settings.corner_angle);
    settings.twist = args.twist.unwrap_or(settings.twist);
    settings.scale = args.scale.unwrap_or(settings.scale);
    settings.caps = args.caps.unwrap_or(settings.caps);
    settings.validate().map_err(|e| EngineError::Other(e.to_string()))?;
    if let Some(existing) = existing
        && !existing.follow_path
        && !args.regenerate
    {
        let unchanged =
            old.as_ref().is_some_and(|old| old.settings == settings && old.path == path) && authoring.old_source.as_ref() == Some(&source);
        if unchanged {
            return Ok(current.map_or_else(|| json!({"active":false}), |f| f.inspect()));
        }
        return Err(sculpted(existing));
    }
    let pipe = Pipe { source, settings: PipeSettings::default(), follow_path: true, generator: Some(Generator::Sweep(Sweep { path, settings })) };
    let built = pipe.rebuild(&authoring.model(s))?;
    // The nominal size of the Form: the largest extent of its controls.
    let size = built.cage.points.iter().copied().collect::<crate::geom::Aabb3>().size();
    install(s, &authoring.frame, pipe, built, size.x.max(size.y).max(size.z).max(0.1))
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
    /// A finished sketch named `name` on `plane` that holds what `draw` draws: its feature id.
    fn sketched(s: &mut Session, plane: &str, name: &str, draw: &[(&str, Value)]) -> u64 {
        s.execute("sketch.create", &json!({"plane":plane,"name":name})).unwrap();
        for (command, request) in draw {
            s.execute(command, request).unwrap_or_else(|error| panic!("{command}: {error}"));
        }
        s.execute("sketch.finish", &json!({})).unwrap();
        s.doc.find_feature(name).unwrap().id
    }
    /// The square of side 10 centred at the origin of the XY plane.
    fn section(s: &mut Session) -> u64 {
        sketched(s, "XY", "Section", &[("sketch.rectangle.two_point", json!({"p0":[-5,-5],"p1":[5,5]}))])
    }
    /// On the XZ plane, whose sketch y runs down the world's Z axis: the line `up` from the
    /// origin to (0, 0, leg) and the line `on` from there 30 mm along X, with the parameter
    /// `leg` at 40 mm.
    fn right_angle(s: &mut Session) -> u64 {
        s.execute("parameters.change", &json!({"name":"leg","expression":"40 mm"})).unwrap();
        let draw = [
            ("sketch.line", json!({"points":[[0,0],[0,"-leg"],[30,"-leg"]],"ids":["up","on"]})),
            ("sketch.constraint.coincident", json!({"a":"up.start","b":"origin"})),
        ];
        sketched(s, "XZ", "Path", &draw)
    }
    /// The volume of the body feature `feature` made, and whether it is one closed shell.
    fn solid(s: &mut Session, feature: u64) -> (f64, bool) {
        let state = s.model.state();
        let name = state.bodies.iter().find(|b| b.feature == feature).map(|b| b.name.to_string()).unwrap_or_else(|| panic!("no body of {feature}"));
        let m = measured(s);
        let body = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == name.as_str()).unwrap_or_else(|| panic!("{name}: {m}")).clone();
        (body["volume_mm3"].as_f64().unwrap(), body["closed"] == true && body["kernel"]["shells"] == 1)
    }

    #[test]
    fn form_sweep_of_a_square_around_a_right_angle_finishes_to_its_mitred_bar_follows_the_path_and_reopens() {
        let mut s = Session::default();
        let profile = section(&mut s);
        let path = right_angle(&mut s);
        let reply = s.execute("form.sweep", &json!({"sketch":profile,"path_sketch":path,"segments":4,"along":7})).unwrap();
        let generator = &reply["pipe"]["generator"]["sweep"];
        assert_eq!(generator["path"], json!({"kind":"sketch","sketch":path,"curves":["up","on"]}));
        assert_eq!(generator["settings"], json!({"segments":4,"along":7,"corner_angle":30.0,"twist":0.0,"scale":1.0,"caps":true}));
        assert!(reply["pipe"].get("settings").is_none(), "{reply}");
        assert!(follows(&s));
        // Eight rings of the square's four corners, a ring every 10 mm, and a quad at each end.
        // The mitre at 40 mm lies in the plane that bisects the corner: the corner (5, 5) of the
        // square, inside the bend, meets it 5 mm before the corner, and (-5, 5) 5 mm past it.
        let cage = open_form(&s).cage;
        assert_eq!((cage.points.len(), cage.faces.len(), cage.edge_creases.len()), (32, 30, 4 * 7 + 4 + 2 * 4));
        for corner in [Vec3::new(5.0, 5.0, 35.0), Vec3::new(-5.0, 5.0, 45.0), Vec3::new(5.0, -5.0, 35.0), Vec3::new(-5.0, -5.0, 45.0)] {
            assert!(cage.points[16..20].iter().any(|p| p.dist(corner) < 1e-9), "{corner:?}: {:?}", &cage.points[16..20]);
        }
        let feature = s.execute("form.prototype.commit", &json!({"name":"Bar","tolerance":0.01})).unwrap()["feature"].as_u64().unwrap();
        assert!(s.model.result(feature).unwrap().error.is_none());
        // The bar's section times its centre line: 100 x (40 + 30). Every face of the cage is
        // flat and every edge round a face sharp, so the Form's surface is the cage's faces; the
        // CAD fit keeps within 0.01 mm of it over the bar's 2 x 100 + 4 x 10 x 70 = 3000 mm2.
        let (volume, closed) = solid(&mut s, feature);
        assert!(closed);
        assert!((volume - 7000.0).abs() < 30.0, "{volume}");
        // Undo takes the finished Form away and redo brings it back.
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(s.model.state().bodies.is_empty());
        s.execute("edit.redo", &json!({})).unwrap();
        assert_eq!(s.model.state().bodies.len(), 1);
        // The Form follows its path: a first leg of 50 makes 100 x (50 + 30).
        s.execute("parameters.change", &json!({"name":"leg","expression":"50 mm"})).unwrap();
        assert!(s.model.result(feature).unwrap().error.is_none());
        let (volume, closed) = solid(&mut s, feature);
        assert!(closed && (volume - 8000.0).abs() < 34.0, "{volume}");
        // The design saves the generator beside the source, with no pipe settings, and reads it back.
        let saved = serde_json::to_value(s.doc.as_ref()).unwrap();
        let record = saved["features"].as_array().unwrap().iter().find(|f| f["id"] == feature).unwrap();
        let pipe = &record["definition"]["pipe"];
        assert_eq!((&pipe["source"]["kind"], &pipe["source"]["sketch"]), (&json!("sketch"), &json!(profile)), "{pipe}");
        assert_eq!(pipe["generator"]["sweep"]["path"], json!({"kind":"sketch","sketch":path,"curves":["up","on"]}), "{record}");
        assert!(pipe.get("settings").is_none(), "{pipe}");
        let restored: crate::doc::Document = serde_json::from_value(saved).unwrap();
        assert_eq!(restored.feature(feature).unwrap(), s.doc.feature(feature).unwrap());
        // Edit Form reopens the generated cage, still following its path: the end ring is the
        // square across the second leg, 30 along it, now at a height of 50.
        s.execute("form.edit", &json!({"feature":feature})).unwrap();
        assert!(follows(&s));
        let form = s.forms_prototype.as_ref().unwrap();
        let end = &form.control_positions()[28..32];
        for corner in [Vec3::new(30.0, 5.0, 55.0), Vec3::new(30.0, -5.0, 55.0), Vec3::new(30.0, 5.0, 45.0), Vec3::new(30.0, -5.0, 45.0)] {
            assert!(end.iter().any(|p| p.dist(corner) < 1e-9), "{corner:?}: {end:?}");
        }
        // Sculpting freezes the cage until it is regenerated on request; undo lets it follow again.
        let p = form.control_positions()[0] + Vec3::X;
        s.execute("form.prototype.set_vertices", &json!({"vertices":[0],"positions":[[p.x,p.y,p.z]]})).unwrap();
        assert!(!follows(&s));
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert!(follows(&s));
        s.execute("form.prototype.redo", &json!({})).unwrap();
        let sculpted = open_form(&s);
        for (command, request) in
            [("form.sweep", json!({"along":14})), ("form.sweep", json!({"path_sketch":path,"path_curves":["up"]})), ("form.pipe", json!({}))]
        {
            let error = s.execute(command, &request).unwrap_err().to_string();
            assert!(error.contains("changing a sculpted sweep requires explicit regeneration from its profile and path"), "{command}: {error}");
            assert_eq!(open_form(&s), sculpted);
        }
        // The unchanged request is accepted and changes nothing, with the path named or kept.
        s.execute("form.sweep", &json!({"sketch":profile,"path_sketch":path})).unwrap();
        s.execute("form.sweep", &json!({})).unwrap();
        assert_eq!(open_form(&s), sculpted);
        // Regenerated with 16 along the path: seventeen rings of four.
        s.execute("form.sweep", &json!({"along":16,"regenerate":true})).unwrap();
        assert!(follows(&s));
        assert_eq!(open_form(&s).cage.points.len(), 17 * 4);
        s.execute("form.prototype.commit", &json!({"tolerance":0.01})).unwrap();
        let (volume, closed) = solid(&mut s, feature);
        assert!(closed && (volume - 8000.0).abs() < 34.0, "{volume}");
    }

    #[test]
    fn form_sweep_keeps_frozen_points_only_while_it_keeps_its_profile_and_path() {
        let mut s = Session::default();
        let profile = section(&mut s);
        let path = right_angle(&mut s);
        // Straight up the Z axis for 30 mm.
        let straight = sketched(&mut s, "XZ", "Straight", &[("sketch.line", json!({"points":[[0,0],[0,-30]],"ids":["rise"]}))]);
        s.execute("form.sweep", &json!({"sketch":profile,"path_sketch":path,"segments":4,"along":7})).unwrap();
        // The first control is a corner of the square where it is drawn, which no path moves.
        s.execute("form.prototype.freeze", &json!({"vertices":[0]})).unwrap();
        assert!(!follows(&s));
        // Regenerated as it was, it keeps the point and does not follow.
        s.execute("form.sweep", &json!({"regenerate":true})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().frozen.iter().copied().collect::<Vec<_>>(), [0]);
        assert!(!follows(&s));
        // Along another path it is a new Form, with no frozen points, that follows its sources.
        s.execute("form.sweep", &json!({"path_sketch":straight,"regenerate":true})).unwrap();
        assert!(s.forms_prototype.as_ref().unwrap().frozen.is_empty());
        assert!(follows(&s));
    }

    /// The curves a 3D sketch command drew.
    fn drawn(reply: &Value) -> Vec<String> {
        reply["curves"].as_array().unwrap().iter().map(|id| id.as_str().unwrap().to_owned()).collect()
    }

    #[test]
    fn form_sweep_takes_a_path_of_cad_edges_or_of_a_3d_sketch_and_keeps_it() {
        // The upright edge of a 20 mm cube at x = 20, y = 0: the square beside it is carried
        // from its lower end, the one nearer the square, 20 mm up as if extruded. Three rings
        // of four corners, the last 20 mm up.
        let mut s = Session::default();
        let profile = section(&mut s);
        s.execute("solid.box", &json!({"length":20,"width":20,"height":20,"body_name":"Support","operation":"new"})).unwrap();
        let mesh = s.model.state().body("Support").unwrap().mesh();
        let on = |p: &Vec3| (p.x - 20.0).abs() < 1e-8 && p.y.abs() < 1e-8;
        let upright = mesh.edges.iter().position(|edge| edge.first().is_some_and(on) && edge.last().is_some_and(on)).unwrap();
        let reply = s.execute("form.sweep", &json!({"sketch":profile,"path_body":"Support","path_edges":[upright],"segments":4,"along":2})).unwrap();
        assert_eq!(reply["pipe"]["generator"]["sweep"]["path"]["kind"], "edges", "{reply}");
        let cage = open_form(&s).cage;
        assert_eq!((cage.points.len(), cage.faces.len()), (12, 2 * 4 + 2));
        for corner in [Vec3::new(5.0, 5.0, 20.0), Vec3::new(-5.0, 5.0, 20.0), Vec3::new(-5.0, -5.0, 20.0), Vec3::new(5.0, -5.0, 20.0)] {
            assert!(cage.points[8..12].iter().any(|p| p.dist(corner) < 1e-9), "{corner:?}: {:?}", &cage.points[8..12]);
        }
        // The open Form keeps its path of edges while other settings change, and each setting
        // it is not given.
        s.execute("form.sweep", &json!({"along":4})).unwrap();
        assert_eq!(open_form(&s).cage.points.len(), 5 * 4);
        let reply = s.execute("form.sweep", &json!({"corner_angle":45,"twist":90,"scale":2,"caps":false})).unwrap();
        let saved = &reply["pipe"]["generator"]["sweep"];
        assert_eq!(saved["settings"], json!({"segments":4,"along":4,"corner_angle":45.0,"twist":90.0,"scale":2.0,"caps":false}));
        assert_eq!((&saved["path"]["kind"], &saved["path"]["body"]), (&json!("edges"), &json!("Support")), "{saved}");
        s.execute("form.sweep", &json!({"corner_angle":30,"twist":0,"scale":1,"caps":true})).unwrap();
        let post = s.execute("form.prototype.commit", &json!({"name":"Post","tolerance":0.01})).unwrap()["feature"].as_u64().unwrap();
        let (volume, closed) = solid(&mut s, post);
        assert!(closed && (volume - 2000.0).abs() < 10.0, "{volume}");

        // The right angle drawn in a 3D sketch makes the cage the one in a sketch of the XZ
        // plane makes, and so does a 3D sketch that holds the profile too, with the curves of
        // each named.
        let mut s = Session::default();
        let profile = section(&mut s);
        let path = right_angle(&mut s);
        s.execute("form.sweep", &json!({"sketch":profile,"path_sketch":path,"segments":4,"along":7})).unwrap();
        let flat = open_form(&s).cage;
        s.execute("form.prototype.close", &json!({})).unwrap();
        s.execute("sketch.create3d", &json!({"name":"Rail"})).unwrap();
        s.execute("sketch.line3d", &json!({"points":[[0,0,0],[0,0,40],[30,0,40]]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        let rail = s.doc.find_feature("Rail").unwrap().id;
        s.execute("form.sweep", &json!({"sketch":profile,"path_sketch":rail,"segments":4,"along":7})).unwrap();
        let near = |a: &[Vec3], b: &[Vec3]| a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.dist(*b) < 1e-9);
        assert!(near(&open_form(&s).cage.points, &flat.points));
        s.execute("form.prototype.close", &json!({})).unwrap();
        s.execute("sketch.create3d", &json!({"name":"Both"})).unwrap();
        let square = drawn(&s.execute("sketch.line3d", &json!({"points":[[-5,-5,0],[5,-5,0],[5,5,0],[-5,5,0],[-5,-5,0]]})).unwrap());
        let legs = drawn(&s.execute("sketch.line3d", &json!({"points":[[0,0,0],[0,0,40],[30,0,40]]})).unwrap());
        s.execute("sketch.finish", &json!({})).unwrap();
        let both = s.doc.find_feature("Both").unwrap().id;
        let reply = s.execute("form.sweep", &json!({"sketch":both,"curves":square,"path_curves":legs,"segments":4,"along":7})).unwrap();
        assert_eq!(reply["pipe"]["generator"]["sweep"]["path"], json!({"kind":"sketch","sketch":both,"curves":legs}));
        assert!(near(&open_form(&s).cage.points, &flat.points));
    }

    #[test]
    fn form_sweep_refuses_what_is_no_path_for_its_profile() {
        let mut s = Session::default();
        let profile = section(&mut s);
        let path = right_angle(&mut s);
        let draw = [("sketch.line", json!({"points":[[0,0],[0,30]],"ids":["rail"]}))];
        let flat = sketched(&mut s, "XY", "Flat", &draw);
        let refused = |s: &mut Session, request: Value| {
            let error = s.execute("form.sweep", &request).unwrap_err().to_string();
            assert!(s.forms_prototype.is_none(), "{request}");
            error
        };
        // No path, a path of a sketch and of a body at once, curves without their sketch where
        // the profile is edges, a sketch that is not there.
        assert!(refused(&mut s, json!({"sketch":profile})).contains("select a sketch or CAD edge path for the sweep"));
        let mixed = refused(&mut s, json!({"sketch":profile,"path_sketch":path,"path_body":"Support"}));
        assert!(mixed.contains("select one sketch path or one body's edges"), "{mixed}");
        assert!(refused(&mut s, json!({"sketch":profile,"path_sketch":999})).contains("the path source sketch is missing"));
        // The profile and the path the same curves: of the same sketch with no curves named.
        let shared = refused(&mut s, json!({"sketch":profile,"path_sketch":profile}));
        assert!(shared.contains("the profile and the path share curves: pick the path in another sketch, or list the curves of each"), "{shared}");
        // A path in the plane of the profile runs along it where it starts.
        let along = refused(&mut s, json!({"sketch":profile,"path_sketch":flat}));
        assert!(along.contains("the profile lies along the path where the path starts"), "{along}");
        // The settings, before anything is built.
        for wrong in [json!({"along":0}), json!({"segments":257}), json!({"twist":1441}), json!({"scale":0}), json!({"corner_angle":0})] {
            let mut request = json!({"sketch":profile,"path_sketch":path});
            request.as_object_mut().unwrap().extend(wrong.as_object().unwrap().clone());
            assert!(refused(&mut s, request).contains("an end scale of 0.01 to 100"), "{wrong}");
        }
        // Four turns of twist in four segments along the path would turn each ring by more than
        // a whole turn from the one before, and the rings would lie where a smaller twist puts them.
        let twisted = refused(&mut s, json!({"sketch":profile,"path_sketch":path,"along":4,"twist":1440}));
        assert!(twisted.contains("must twist the profile by less than a half turn"), "{twisted}");
        // An open profile with a leg up a straight path: 10 up Z from the origin, then 10 along X.
        let elbow = sketched(&mut s, "XZ", "Elbow", &[("sketch.line", json!({"points":[[0,0],[0,-10],[10,-10]]}))]);
        let straight = sketched(&mut s, "XZ", "Straight", &[("sketch.line", json!({"points":[[0,0],[0,-30]]}))]);
        let strip = refused(&mut s, json!({"sketch":elbow,"path_sketch":straight,"segments":2,"along":1}));
        assert!(
            strip.contains("the profile lies along the path where the path starts, or two neighbouring points of the swept profile do"),
            "{strip}"
        );
        // A profile wider than the first leg is long folds into the corner: 100 wide, set back
        // 50 from the corner on a leg of 40.
        let wide = sketched(&mut s, "XY", "Wide", &[("sketch.rectangle.two_point", json!({"p0":[-50,-5],"p1":[50,5]}))]);
        let folds = refused(&mut s, json!({"sketch":wide,"path_sketch":path,"segments":4,"along":7}));
        assert!(folds.contains("the profile reaches 50.000 mm into a corner or bend of the path where the path leaves it 40.000 mm"), "{folds}");
        // A path of two runs.
        let apart = [("sketch.line", json!({"points":[[0,0],[0,-10]]})), ("sketch.line", json!({"points":[[0,-20],[0,-30]]}))];
        let two = sketched(&mut s, "XZ", "Two", &apart);
        let runs = refused(&mut s, json!({"sketch":profile,"path_sketch":two}));
        assert!(runs.contains("a Form Sweep path is one chain of curves without branches, and these curves make 2 separate runs"), "{runs}");
    }
}
