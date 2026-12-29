//! Form Revolve: a profile of sketch curves or CAD edges turned about an axis becomes an editable
//! cage. The Form keeps its source the way a Form Pipe does, with the turn and its axis as its
//! generator.
use super::pipe::{Wording, authoring, install, pick_source, sculpted};
use super::*;
use crate::doc::forms::{Generator, Pipe, PipeSource, Revolve};
use solidcraft_feature_forms::pipe_network::PipeSettings;

const WORDING: Wording = Wording { tool: "Form Revolve", made: "a revolved Form", noun: "profile", source: "profile", purpose: "revolve" };

fn error(message: &str) -> EngineError {
    EngineError::Other(message.into())
}

pub(super) fn create(s: &mut Session, p: &Value) -> Result<Value> {
    let args: params::Revolve = parse(p)?;
    let authoring = authoring(s, &WORDING)?;
    let to_author = crate::kernel::affine::inverse(&authoring.frame).map_err(|_| error("the pipe author frame is not invertible"))?;
    let current = s.forms_prototype.as_ref();
    let existing = current.and_then(|f| f.pipe.as_deref());
    let source = pick_source(&authoring, &WORDING, args.sketch, args.curves, args.body, args.edges)?;
    // The open Form's turn as it is saved, in the author's frame as `authoring` has its source.
    let old = existing.and_then(|pipe| {
        let mut saved = pipe.clone();
        saved.transform_picks(&to_author);
        match saved.generator {
            Some(Generator::Revolve(revolve)) => Some(revolve),
            _ => None,
        }
    });
    let axis = match args.axis {
        // Read as a Revolve reads its own, with a bare name a line of the profile's sketch, and
        // carried from the world into the author's frame as a new feature's geometry is.
        Some(_) => {
            let of_profile = match &source {
                PipeSource::Sketch { sketch, .. } => sketch.0,
                PipeSource::Edges { .. } => 0,
            };
            let mut axis = crate::cmd::features::axis_param(s, of_profile, p, "form.revolve")?;
            if !crate::doc::is_identity(&to_author) {
                axis.transform_geometry(&to_author);
            }
            axis
        }
        None => old.as_ref().map(|revolve| revolve.axis.clone()).ok_or_else(|| error("select the axis to turn the profile about"))?,
    };
    let mut settings = old.as_ref().map(|revolve| revolve.settings.clone()).unwrap_or_default();
    settings.angle = args.angle.unwrap_or(settings.angle);
    settings.symmetric = args.symmetric.unwrap_or(settings.symmetric);
    settings.segments = args.segments.unwrap_or(settings.segments);
    settings.around = args.around.unwrap_or(settings.around);
    settings.corner_angle = args.corner_angle.unwrap_or(settings.corner_angle);
    settings.caps = args.caps.unwrap_or(settings.caps);
    settings.validate().map_err(|e| EngineError::Other(e.to_string()))?;
    if let Some(existing) = existing
        && !existing.follow_path
        && !args.regenerate
    {
        let unchanged =
            old.as_ref().is_some_and(|old| old.settings == settings && old.axis == axis) && authoring.old_source.as_ref() == Some(&source);
        if unchanged {
            return Ok(current.map_or_else(|| json!({"active":false}), |f| f.inspect()));
        }
        return Err(sculpted(existing));
    }
    let pipe = Pipe { source, settings: PipeSettings::default(), follow_path: true, generator: Some(Generator::Revolve(Revolve { axis, settings })) };
    let (built, about) = pipe.rebuild_about(&authoring.model(s))?;
    // The nominal size of the Form: how far its controls reach from the axis.
    let reach = about.map_or(0.0, |(origin, direction)| solidcraft_kernel::cage_profile::reach_from_axis(&built.cage.points, origin, direction));
    install(s, &authoring.frame, pipe, built, reach.max(0.1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::forms::Definition;
    use solidcraft_kernel::api::Vec3;
    use std::f64::consts::PI;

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
    /// A half disc on the XZ plane: the line `axis` up the sketch's vertical through the origin,
    /// twice the parameter `radius` long (10 mm) with the origin in its middle, and the arc `arc`
    /// about the origin from its lower end round to its upper end.
    fn half_disc(s: &mut Session) -> u64 {
        s.execute("parameters.change", &json!({"name":"radius","expression":"10 mm"})).unwrap();
        let draw = [
            ("sketch.line", json!({"points":[[0,-10],[0,10]],"ids":["axis"]})),
            ("sketch.arc.center_point", json!({"center":[0,0],"start":[0,-10],"end":[0,10],"id":"arc"})),
            ("sketch.constraint.vertical", json!({"line":"axis"})),
            ("sketch.constraint.midpoint", json!({"point":"origin","line":"axis"})),
            ("sketch.dimension", json!({"entities":["axis"],"value":"radius * 2"})),
        ];
        sketched(s, "XZ", "Half disc", &draw)
    }
    /// A rectangle from 10 to 20 mm beside the sketch's vertical and 20 mm up it, and the
    /// construction line `axis` up that vertical from the origin.
    fn ring_section(s: &mut Session) -> u64 {
        let draw = [
            ("sketch.rectangle.two_point", json!({"p0":[10,0],"p1":[20,20]})),
            ("sketch.line", json!({"points":[[0,0],[0,30]],"ids":["axis"],"construction":true})),
        ];
        sketched(s, "XZ", "Section", &draw)
    }
    /// How far the surface through sixteen points of a circle lies inside it at the most, as a
    /// share of its radius: the controls lie at 3 / (2 + cos 22.5) = 1.026034 of the radius, and
    /// half way between two points the curve is (2 cos 33.75 + 46 cos 11.25) / 48 = 0.974564 of
    /// that, 0.999936.
    const DEFICIT: f64 = 6.4e-5;
    /// The area inside the Form's curve through sixteen points of a circle of radius 1. The
    /// curve is a closed cubic spline whose sixteen controls lie at c = 1.026034; a span between
    /// four controls, an angle t = 22.5 degrees apart, adds c^2 (245 sin t + 56 sin 2t + sin 3t)
    /// / 720 to the area: 16 x 1.052746 x 134.279 / 720 = 3.141377, where a circle has pi.
    const TURN_16: f64 = 3.141_377;
    /// The same through 32 points: c = 1.006446 and t = 11.25 degrees, 32 x 1.012934 x 69.78297
    /// / 720 = 3.141580.
    const TURN_32: f64 = 3.141_580;
    /// The length of the curve through sixteen points of a circle of radius 1, integrated over
    /// its spans, where a circle has 2 pi = 6.283185.
    const TURN_16_LENGTH: f64 = 6.282_970;
    /// The same for a quarter turn in four steps, between the curve and the axis, and the
    /// curve's length. The curve passes through five points of the quarter circle and runs out
    /// straight at both ends, as every open edge of a Form does: its controls are the two end
    /// points and, at 22.5, 45 and 67.5 degrees, points at 1.032657, 1.023404 and 1.032657 of
    /// the radius. Integrated over its four spans: 0.782376 where a quarter circle has pi / 4 =
    /// 0.785398, and 1.568624 where it has pi / 2 = 1.570796.
    const QUARTER_4: f64 = 0.782_376;
    const QUARTER_4_LENGTH: f64 = 1.568_624;

    #[test]
    fn form_revolve_of_a_sketch_half_disc_about_its_diameter_finishes_to_a_sphere_follows_the_sketch_and_reopens() {
        let mut s = Session::default();
        let sketch = half_disc(&mut s);
        let reply = s.execute("form.revolve", &json!({"sketch":sketch,"axis":"axis"})).unwrap();
        assert_eq!(
            reply["pipe"]["generator"]["revolve"]["settings"],
            json!({"angle":360.0,"symmetric":false,"segments":16,"around":16,"corner_angle":30.0,"caps":true})
        );
        // The axis is saved as a Revolve's: a line of the profile's sketch.
        assert_eq!(reply["pipe"]["generator"]["revolve"]["axis"], json!({"type":"sketch_line","curve":"axis"}));
        assert!(reply["pipe"].get("settings").is_none(), "{reply}");
        assert!(follows(&s));
        // The diameter lies on the axis and is left out; the arc meets the axis at both ends.
        // Sixteen rings of 13 controls between two grids of nine: 226 controls, 224 quads.
        let cage = open_form(&s).cage;
        assert_eq!((cage.points.len(), cage.faces.len()), (16 * 13 + 2 * 9, 16 * 12 + 2 * 16));
        assert!(cage.edge_creases.is_empty() && cage.vertex_creases.is_empty());
        let feature = s.execute("form.prototype.commit", &json!({"name":"Ball","tolerance":0.01})).unwrap()["feature"].as_u64().unwrap();
        assert!(s.model.result(feature).unwrap().error.is_none());
        // A sphere of radius 10: 4/3 pi 1000 = 4188.790. The Form's surface passes through the
        // sphere at every control and lies inside it between them, by at most the deficit of a
        // circle through 16 points around the axis and of one through 32 along the profile, less
        // than twice the first. The CAD fit stays within 0.01 mm of that. Both over the sphere's
        // 400 pi mm2.
        let within = |radius: f64| (0.01 + 2.0 * DEFICIT * radius) * 4.0 * PI * radius * radius;
        let m = measured(&mut s);
        assert_eq!(m["bodies"].as_array().unwrap().len(), 1, "{m}");
        assert_eq!(m["bodies"][0]["closed"], true, "{m}");
        assert_eq!(m["bodies"][0]["kernel"]["shells"], 1, "{m}");
        let volume = m["total"]["volume_mm3"].as_f64().unwrap();
        assert!((volume - 4000.0 / 3.0 * PI).abs() < within(10.0), "{volume}");
        let bbox = &m["bodies"][0]["bbox"];
        for axis in 0..3 {
            assert!((bbox["min"][axis].as_f64().unwrap() + 10.0).abs() < 0.02 && (bbox["max"][axis].as_f64().unwrap() - 10.0).abs() < 0.02, "{bbox}");
        }
        // Undo takes the finished Form away and redo brings it back.
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(s.model.state().bodies.is_empty());
        s.execute("edit.redo", &json!({})).unwrap();
        assert_eq!(s.model.state().bodies.len(), 1);
        // The Form follows its sketch: a radius of 12 rebuilds the saved feature to 4/3 pi 1728 = 7238.229.
        s.execute("parameters.change", &json!({"name":"radius","expression":"12 mm"})).unwrap();
        assert!(s.model.result(feature).unwrap().error.is_none());
        let volume = measured(&mut s)["total"]["volume_mm3"].as_f64().unwrap();
        assert!((volume - 2304.0 * PI).abs() < within(12.0), "{volume}");
        // The design saves the generator beside the source, with no pipe settings, and reads it back.
        let saved = serde_json::to_value(s.doc.as_ref()).unwrap();
        let record = saved["features"].as_array().unwrap().iter().find(|f| f["id"] == feature).unwrap();
        let pipe = &record["definition"]["pipe"];
        assert_eq!(pipe["generator"]["revolve"]["settings"]["angle"], 360.0, "{record}");
        assert_eq!(pipe["generator"]["revolve"]["axis"], json!({"type":"sketch_line","curve":"axis"}), "{record}");
        assert!(pipe.get("settings").is_none(), "{pipe}");
        let restored: crate::doc::Document = serde_json::from_value(saved).unwrap();
        assert_eq!(restored.feature(feature).unwrap(), s.doc.feature(feature).unwrap());
        // Edit Form reopens the generated cage, still following the sketch: its poles lie 12 mm
        // up and down the axis.
        s.execute("form.edit", &json!({"feature":feature})).unwrap();
        assert!(follows(&s));
        let form = s.forms_prototype.as_ref().unwrap();
        let poles = [form.control_positions()[208], form.control_positions()[217]];
        assert!(poles.iter().all(|pole| pole.x.abs() < 1e-9 && pole.y.abs() < 1e-9 && (11.9..12.4).contains(&pole.z.abs())), "{poles:?}");
        // Sculpting freezes the cage until it is regenerated on request; undo lets it follow again.
        let p = form.control_positions()[0] + Vec3::X;
        s.execute("form.prototype.set_vertices", &json!({"vertices":[0],"positions":[[p.x,p.y,p.z]]})).unwrap();
        assert!(!follows(&s));
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert!(follows(&s));
        s.execute("form.prototype.redo", &json!({})).unwrap();
        let sculpted = open_form(&s);
        for (command, request) in [("form.revolve", json!({"around":24})), ("form.revolve", json!({"axis":"Z"})), ("form.pipe", json!({}))] {
            let error = s.execute(command, &request).unwrap_err().to_string();
            assert!(error.contains("changing a sculpted revolve requires explicit regeneration from its profile"), "{command}: {error}");
            assert_eq!(open_form(&s), sculpted);
        }
        // The unchanged request is accepted and changes nothing, with the axis named or kept.
        s.execute("form.revolve", &json!({"sketch":sketch,"axis":"axis"})).unwrap();
        s.execute("form.revolve", &json!({})).unwrap();
        assert_eq!(open_form(&s), sculpted);
        // Regenerated with 24 around the axis: 24 rings of 11 controls between two grids of 3 by
        // 3 cells in each of four wedges, 1 + 4 x 2 + 4 x 4 = 25 controls each.
        s.execute("form.revolve", &json!({"around":24,"regenerate":true})).unwrap();
        assert!(follows(&s));
        assert_eq!(open_form(&s).cage.points.len(), 24 * 11 + 2 * 25);
        s.execute("form.prototype.commit", &json!({"tolerance":0.01})).unwrap();
        let volume = measured(&mut s)["total"]["volume_mm3"].as_f64().unwrap();
        assert!((volume - 2304.0 * PI).abs() < within(12.0), "{volume}");
    }

    /// What Finish makes stays as the card chose it when the Form is turned again: a sphere's
    /// closed cage set to make a surface still makes one with 24 around the axis, and with
    /// regeneration after a sculpt.
    #[test]
    fn form_revolve_keeps_the_chosen_result_when_it_turns_the_profile_again() {
        use crate::doc::forms::FormResult;
        let mut s = Session::default();
        let sketch = half_disc(&mut s);
        s.execute("form.revolve", &json!({"sketch":sketch,"axis":"axis"})).unwrap();
        assert_eq!(s.execute("form.prototype.finish_options", &json!({"result":"surface"})).unwrap()["result"], "surface");
        let reply = s.execute("form.revolve", &json!({"around":24})).unwrap();
        assert_eq!(reply["result"], "surface", "{reply}");
        assert_eq!(open_form(&s).cage.points.len(), 24 * 11 + 2 * 25);
        let p = s.forms_prototype.as_ref().unwrap().control_positions()[0] + Vec3::X;
        s.execute("form.prototype.set_vertices", &json!({"vertices":[0],"positions":[[p.x,p.y,p.z]]})).unwrap();
        s.execute("form.revolve", &json!({"around":16,"regenerate":true})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().result, Some(FormResult::Surface));
        let feature = s.execute("form.prototype.commit", &json!({"tolerance":0.01})).unwrap()["feature"].as_u64().unwrap();
        let state = s.model.state();
        let body = &state.bodies.iter().find(|b| b.feature == feature).unwrap().body;
        assert!(body.is_surface(), "the closed cage makes the surface the card chose");
    }

    #[test]
    fn form_revolve_turns_a_closed_profile_into_a_ring_and_a_part_of_one_with_closed_ends() {
        let mut s = Session::default();
        let sketch = ring_section(&mut s);
        let before = s.doc.clone();
        s.execute("form.prototype.create", &json!({})).unwrap();
        let primitive = open_form(&s);
        // The panel's preview stages the turn and Cancel restores the primitive.
        let request = json!({"sketch":sketch,"axis":"axis","segments":12});
        s.execute("form.prototype.tool.begin", &json!({})).unwrap();
        s.execute("form.prototype.tool.preview", &json!({"revolve":request})).unwrap();
        assert!(matches!(s.forms_prototype.as_ref().unwrap().pipe.as_ref().unwrap().generator, Some(Generator::Revolve(_))));
        s.execute("form.prototype.tool.cancel", &json!({})).unwrap();
        assert_eq!(open_form(&s), primitive);
        assert!(std::sync::Arc::ptr_eq(&before, &s.doc), "a preview leaves the document alone");
        // The construction line is the axis and no part of the profile: the sketch's profile is
        // the rectangle. Sixteen rings of twelve controls, four of them sharp circles.
        s.execute("form.revolve", &request).unwrap();
        let cage = open_form(&s).cage;
        assert_eq!((cage.points.len(), cage.faces.len(), cage.edge_creases.len()), (16 * 12, 16 * 12, 4 * 16));
        s.execute("form.prototype.commit", &json!({"name":"Ring","tolerance":0.01})).unwrap();
        // The ring of the rectangle: (400 - 100) 20 = 6000 times the area inside a circle of
        // radius 1, which is pi for 18849.556. The Form's circles pass through sixteen points:
        // 6000 x 3.141377 = 18848.262. Its quads meet four to a point, so the CAD faces are the
        // Form's own surface.
        let m = measured(&mut s);
        assert_eq!(m["bodies"][0]["closed"], true, "{m}");
        let volume = m["total"]["volume_mm3"].as_f64().unwrap();
        assert!((volume - 6000.0 * TURN_16).abs() < 0.05, "{volume}");
        let bbox = &m["bodies"][0]["bbox"];
        // Around the world Z axis, which the sketch's vertical is on the XZ plane: 20 mm to every
        // side of it and 20 mm along it.
        for axis in 0..2 {
            assert!((bbox["min"][axis].as_f64().unwrap() + 20.0).abs() < 0.02 && (bbox["max"][axis].as_f64().unwrap() - 20.0).abs() < 0.02, "{bbox}");
        }
        assert!((bbox["max"][2].as_f64().unwrap() - bbox["min"][2].as_f64().unwrap() - 20.0).abs() < 0.02, "{bbox}");

        // A quarter of it, half to each side of the sketch, with closed ends: 6000 times the area
        // of a quarter circle of radius 1, pi / 4 for 4712.389. In four steps the Form's curves
        // run out straight at the ends: 6000 x 0.782376 = 4694.256.
        let mut s = Session::default();
        let sketch = ring_section(&mut s);
        s.execute("form.revolve", &json!({"sketch":sketch,"axis":"axis","angle":90,"symmetric":true,"segments":12,"around":4})).unwrap();
        // Five rings of twelve and at each end a grid of 2 by 4 quads with three controls inside.
        let cage = open_form(&s).cage;
        assert_eq!((cage.points.len(), cage.faces.len()), (5 * 12 + 2 * 3, 4 * 12 + 2 * 8));
        s.execute("form.prototype.commit", &json!({"name":"Quarter","tolerance":0.01})).unwrap();
        let m = measured(&mut s);
        assert_eq!(m["bodies"][0]["closed"], true, "{m}");
        let volume = m["total"]["volume_mm3"].as_f64().unwrap();
        assert!((volume - 6000.0 * QUARTER_4).abs() < 0.05, "{volume}");
        // Half of the angle to each side of the sketch plane XZ: 20 sin 45 = 14.142 to each side.
        let bbox = &m["bodies"][0]["bbox"];
        assert!((bbox["min"][1].as_f64().unwrap() + 14.142).abs() < 0.02 && (bbox["max"][1].as_f64().unwrap() - 14.142).abs() < 0.02, "{bbox}");
        // Without closed ends it is a sheet: two round faces 20 mm high on quarter circles of
        // radius 10 and 20, and two flat ones between them, (30 x 20) and (400 - 100) times the
        // length and the area of a quarter circle of radius 1, 450 pi = 1413.717 mm2. In four
        // steps: 600 x 1.568624 + 600 x 0.782376 = 1410.600.
        let mut s = Session::default();
        let sketch = ring_section(&mut s);
        s.execute("form.revolve", &json!({"sketch":sketch,"axis":"axis","angle":90,"segments":12,"around":4,"caps":false})).unwrap();
        s.execute("form.prototype.commit", &json!({"tolerance":0.01})).unwrap();
        let m = measured(&mut s);
        assert_eq!(m["bodies"][0]["closed"], false, "{m}");
        let area = m["bodies"][0]["area_mm2"].as_f64().unwrap();
        assert!((area - 600.0 * (QUARTER_4_LENGTH + QUARTER_4)).abs() < 0.01, "{area}");
    }

    #[test]
    fn form_revolve_takes_a_stated_axis_and_a_cad_edge_and_keeps_its_axis() {
        // A circle of radius 5 at 15 mm from the origin of the XY plane, about the world Y axis
        // through the origin: a torus of 2 pi^2 15 x 25 = 7402.203 mm3 and 4 pi^2 15 x 5 mm2.
        let mut s = Session::default();
        let sketch = sketched(&mut s, "XY", "Tube", &[("sketch.circle.center", json!({"center":[15,0],"radius":5,"id":"rim"}))]);
        let other = sketched(&mut s, "XY", "Centre", &[("sketch.line", json!({"points":[[0,-5],[0,5]],"ids":["middle"],"construction":true}))]);
        let reply = s.execute("form.revolve", &json!({"sketch":sketch,"axis":{"dir":[0,2,0]}})).unwrap();
        let stated = json!({"type":"line","origin":[0.0,0.0,0.0],"dir":[0.0,2.0,0.0]});
        assert_eq!(reply["pipe"]["generator"]["revolve"]["axis"], stated);
        let about_line = open_form(&s).cage;
        // The world's Y axis, the sketch's own and a line of another sketch along it are the
        // same line and make the same cage, each saved as a Revolve saves it.
        for (axis, saved) in [
            (json!("Y"), json!({"type":"world","axis":"Y"})),
            (json!("y"), json!({"type":"sketch_axis","axis":"y"})),
            (json!({"sketch":other,"curve":"middle"}), json!({"type":"sketch_line","curve":"middle","sketch":other})),
        ] {
            let reply = s.execute("form.revolve", &json!({"axis":axis})).unwrap();
            assert_eq!(reply["pipe"]["generator"]["revolve"]["axis"], saved);
            let cage = open_form(&s).cage;
            assert!(cage.points.iter().zip(&about_line.points).all(|(a, b)| a.dist(*b) < 1e-9), "{axis}");
        }
        // Without an axis the open Form keeps the one it has, and its other settings.
        s.execute("form.revolve", &json!({"axis":{"dir":[0,2,0]}})).unwrap();
        let reply = s.execute("form.revolve", &json!({"around":32})).unwrap();
        assert_eq!(reply["pipe"]["generator"]["revolve"]["axis"], stated);
        assert_eq!(open_form(&s).cage.points.len(), 32 * 16);
        s.execute("form.prototype.commit", &json!({"name":"Torus","tolerance":0.01})).unwrap();
        let m = measured(&mut s);
        assert_eq!(m["bodies"][0]["closed"], true, "{m}");
        // Sixteen points round the tube and 32 around the axis. The tube's section is 25 times
        // the area inside a circle of radius 1 and its centre goes 15 times round one: 2 x 15
        // x 25 = 750 times the two areas, 750 x 3.141377 x 3.141580 = 7401.665. The sketch's
        // circle reaches the Form as chords that lie up to 0.00025 mm inside it, and the Form's
        // points on them: that takes up to 10 pi x 0.00025 = 0.00785 mm2 off the section and,
        // on the centre's way of 30 pi, 0.740 mm3 off the volume.
        let volume = m["total"]["volume_mm3"].as_f64().unwrap();
        let whole = 750.0 * TURN_16 * TURN_32;
        assert!(volume < whole + 0.05 && volume > whole - 0.74 - 0.05, "{volume}");
        let bbox = &m["bodies"][0]["bbox"];
        assert!((bbox["min"][1].as_f64().unwrap() + 5.0).abs() < 0.02 && (bbox["max"][2].as_f64().unwrap() - 20.0).abs() < 0.02, "{bbox}");

        // CAD edges: one upright edge of a 20 mm cube about the upright edge beside it is a
        // sleeve of radius 20 and height 20, 800 pi mm2.
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":20,"width":20,"height":20,"body_name":"Support","operation":"new"})).unwrap();
        let mesh = s.model.state().body("Support").unwrap().mesh();
        let upright = |x: f64, y: f64| {
            let on = |p: &Vec3| (p.x - x).abs() < 1e-8 && (p.y - y).abs() < 1e-8;
            mesh.edges.iter().position(|edge| edge.first().is_some_and(on) && edge.last().is_some_and(on)).unwrap()
        };
        let profile = upright(20.0, 0.0);
        // The axis is the edge a point picks, as a Revolve's: here the upright one at x = y = 0.
        let reply = s.execute("form.revolve", &json!({"body":"Support","edges":[profile],"axis":{"edge":[0,0,10]},"segments":2})).unwrap();
        let axis = &reply["pipe"]["generator"]["revolve"]["axis"];
        assert_eq!((&axis["type"], &axis["geo"]["type"], &axis["geo"]["at"]), (&json!("model"), &json!("edge"), &json!([0.0, 0.0, 10.0])), "{axis}");
        // Sixteen rings of three controls, 20 x 1.026034 = 20.52 mm from the edge at x = y = 0.
        let cage = open_form(&s).cage;
        assert_eq!((cage.points.len(), cage.faces.len()), (16 * 3, 16 * 2));
        let form = s.forms_prototype.as_ref().unwrap();
        assert!(form.control_positions().iter().all(|p| ((p.x * p.x + p.y * p.y).sqrt() - 20.52).abs() < 0.01));
        // Any other edge may be the axis; here the one across the cube.
        s.execute("form.revolve", &json!({"axis":{"edge":[20,20,10]}})).unwrap();
        let form = s.forms_prototype.as_ref().unwrap();
        let from_edge = |p: &Vec3| ((p.x - 20.0) * (p.x - 20.0) + (p.y - 20.0) * (p.y - 20.0)).sqrt();
        assert!(form.control_positions().iter().all(|p| (from_edge(p) - 20.52).abs() < 0.01));
        // A profile of edges has no sketch whose line or axis could be meant.
        for own in [json!("y"), json!("middle")] {
            let error = s.execute("form.revolve", &json!({"axis":own})).unwrap_err().to_string();
            assert!(error.contains("the profile is not drawn in one"), "{own}: {error}");
        }
        s.execute("form.revolve", &json!({"axis":{"edge":[0,0,10]}})).unwrap();
        s.execute("form.prototype.commit", &json!({"name":"Sleeve","tolerance":0.01})).unwrap();
        let m = measured(&mut s);
        let sleeve = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] != "Support").unwrap();
        assert_eq!(sleeve["closed"], false, "{sleeve}");
        // 20 mm high on a circle of radius 20, 800 pi = 2513.274 mm2: through sixteen points,
        // 400 x 6.282970 = 2513.188.
        let area = sleeve["area_mm2"].as_f64().unwrap();
        assert!((area - 400.0 * TURN_16_LENGTH).abs() < 0.01, "{area}");
    }

    #[test]
    fn form_revolve_of_a_triangle_finishes_to_a_cone_with_a_pointed_tip() {
        // A triangle with one side on the sketch's vertical, 10 wide and 20 high: a cone of
        // 100 x 20 / 3 times the area inside a circle of radius 1, pi for 2094.395. Its tip is
        // pointed: the slant leaves the axis at atan(10 / 20) = 26.6 degrees.
        let cone = |s: &mut Session, around: usize| {
            let draw = [("sketch.line", json!({"points":[[0,0],[10,0],[0,20]],"closed":true,"ids":["base","slant","axis"]}))];
            let sketch = sketched(s, "XZ", "Triangle", &draw);
            s.execute("form.revolve", &json!({"sketch":sketch,"axis":"axis","around":around})).unwrap();
            let form = open_form(s);
            s.execute("form.prototype.commit", &json!({"name":"Cone","tolerance":0.01})).unwrap();
            let m = measured(s);
            assert_eq!(m["bodies"][0]["closed"], true, "{m}");
            (form.cage, m["total"]["volume_mm3"].as_f64().unwrap())
        };
        // Sixteen around: the side on the axis is left out, the base takes 5 of the 16 segments
        // and the slant 11. Six stations are added beside the tip, whose grid is two cells deep,
        // 23 in all, 19 of them between the two grids of nine controls. The tip is fixed and the
        // base a sharp circle. 2000 / 3 x 3.141377 = 2094.251.
        let mut s = Session::default();
        let (cage, volume) = cone(&mut s, 16);
        assert_eq!((cage.points.len(), cage.vertex_creases.len(), cage.edge_creases.len()), (16 * 19 + 2 * 9, 1, 16));
        assert!((volume - 2000.0 / 3.0 * TURN_16).abs() < 0.05, "{volume}");
        // 32 around: the grids are four cells deep, 9 x 9 - 32 = 49 controls each. The way from
        // the tip to the next station, 2.032789, is as long as 4, 6, 10, 18, 34 and 66 cells with
        // none to five rings whose spacing doubles; 2.032789 / 34 = 0.0598 is longer than a cell
        // may be, 0.0588, and 2.032789 / 66 the first short enough. Three stations inside the
        // grid and five rings are added, 25 in all. The base's grid ends four stations from the
        // foot and the tip's four cells from the tip: 17 stations between them. 2000 / 3 x
        // 3.141580 = 2094.387.
        let mut s = Session::default();
        let (cage, volume) = cone(&mut s, 32);
        assert_eq!(cage.points.len(), 32 * 17 + 2 * 49);
        assert!((volume - 2000.0 / 3.0 * TURN_32).abs() < 0.05, "{volume}");
    }

    /// The corners of the box around the body that is, or is not, named `name`.
    fn boxed(s: &mut Session, name: &str, is: bool) -> [[f64; 3]; 2] {
        let m = measured(s);
        let body = m["bodies"].as_array().unwrap().iter().find(|b| (b["name"] == name) == is).unwrap_or_else(|| panic!("{name}: {m}")).clone();
        ["min", "max"].map(|corner| [0, 1, 2].map(|axis| body["bbox"][corner][axis].as_f64().unwrap()))
    }
    /// Within 0.1 mm: a Form is finished to 0.01 mm, and the turns told apart lie 20 mm apart.
    fn near(got: [[f64; 3]; 2], want: [[f64; 3]; 2]) -> bool {
        got.iter().flatten().zip(want.iter().flatten()).all(|(a, b)| (a - b).abs() < 0.1)
    }
    /// A 20 mm cube "Support" with a corner at the origin, and the index of its upright edge
    /// at x = 20, y = 0.
    fn cube(s: &mut Session) -> usize {
        s.execute("solid.box", &json!({"length":20,"width":20,"height":20,"body_name":"Support","operation":"new"})).unwrap();
        let mesh = s.model.state().body("Support").unwrap().mesh();
        let on = |p: &Vec3| (p.x - 20.0).abs() < 1e-8 && p.y.abs() < 1e-8;
        mesh.edges.iter().position(|edge| edge.first().is_some_and(on) && edge.last().is_some_and(on)).unwrap()
    }

    #[test]
    fn form_revolve_turns_a_sketch_profile_the_way_a_solid_revolve_does_and_edges_right_handed() {
        // The rectangle from 10 to 20 mm beside the Y axis of the XY plane and 20 mm along it,
        // turned by a quarter about that axis. The sketch's normal is +Z: a positive angle takes
        // the rectangle up from z = 0 to where it stands in the YZ plane between z = 10 and 20,
        // so the part reaches from 0 to 20 along X, Y and Z, whichever way the axis is drawn or
        // stated. A negative angle takes it down. A solid Revolve of the same sketch says so too.
        for (drawn, axis) in [
            ([[0, 0], [0, 30]], json!("axis")),
            ([[0, 30], [0, 0]], json!("axis")),
            ([[0, 0], [0, 30]], json!("y")),
            ([[0, 0], [0, 30]], json!("Y")),
            ([[0, 0], [0, 30]], json!({"dir":[0,1,0]})),
            ([[0, 0], [0, 30]], json!({"dir":[0,-1,0]})),
        ] {
            for (angle, z) in [(90.0, [0.0, 20.0]), (-90.0, [-20.0, 0.0])] {
                let mut s = Session::default();
                let draw = [
                    ("sketch.rectangle.two_point", json!({"p0":[10,0],"p1":[20,20]})),
                    ("sketch.line", json!({"points":drawn,"ids":["axis"],"construction":true})),
                ];
                let sketch = sketched(&mut s, "XY", "Section", &draw);
                let want = [[0.0, 0.0, z[0]], [20.0, 20.0, z[1]]];
                s.execute("solid.revolve", &json!({"sketch":sketch,"axis":axis,"angle":format!("{angle} deg"),"body_name":"Solid"})).unwrap();
                let solid = boxed(&mut s, "Solid", true);
                assert!(near(solid, want), "solid {axis} {angle}: {solid:?}");
                s.execute("form.revolve", &json!({"sketch":sketch,"axis":axis,"angle":angle,"segments":12})).unwrap();
                s.execute("form.prototype.commit", &json!({"name":"Turned","tolerance":0.01})).unwrap();
                let form = boxed(&mut s, "Solid", false);
                assert!(near(form, want), "form {axis} {angle}: {form:?}");
            }
        }
        // A profile of edges has no sketch plane and turns right-handed about its axis, which an
        // edge gives along its largest positive component: the upright edge at x = 20, y = 0 of
        // a cube about the upright edge at x = y = 0, which points up, goes from +X towards +Y
        // and ends 20 mm along Y. A negative angle takes it towards -Y.
        for (angle, y) in [(90.0, 20.0), (-90.0, -20.0)] {
            let mut s = Session::default();
            let profile = cube(&mut s);
            let request = json!({"body":"Support","edges":[profile],"axis":{"edge":[0,0,10]},"angle":angle,"segments":2,"around":4});
            s.execute("form.revolve", &request).unwrap();
            // Five rings of three controls.
            let controls = s.forms_prototype.as_ref().unwrap().control_positions();
            assert_eq!(controls.len(), 5 * 3);
            assert!(controls.iter().all(|p| p.x > -1e-6 && p.y * y > -1e-6), "{angle}: {controls:?}");
            assert!(controls.iter().any(|p| p.x.abs() < 1e-6 && (p.y - y).abs() < 1e-6), "{angle}: {controls:?}");
        }
    }

    #[test]
    fn form_revolve_follows_the_parameter_its_stated_axis_is_given_with() {
        // The tube of radius 5 at 15 mm from the origin, about a line along Y through (w, 0, 0).
        // The ring's volume goes with the way of the tube's centre round the axis: with w = -5
        // that is 20 mm from it, and the ring 20 / 15 of what it is with w = 0.
        let mut s = Session::default();
        s.execute("parameters.change", &json!({"name":"w","expression":"0 mm"})).unwrap();
        let sketch = sketched(&mut s, "XY", "Tube", &[("sketch.circle.center", json!({"center":[15,0],"radius":5,"id":"rim"}))]);
        let reply = s.execute("form.revolve", &json!({"sketch":sketch,"axis":{"origin":["w",0,0],"dir":[0,1,0]}})).unwrap();
        assert_eq!(reply["pipe"]["generator"]["revolve"]["axis"], json!({"type":"line","origin":["w",0.0,0.0],"dir":[0.0,1.0,0.0]}));
        let feature = s.execute("form.prototype.commit", &json!({"name":"Ring","tolerance":0.01})).unwrap()["feature"].as_u64().unwrap();
        let volume = |s: &mut Session| measured(s)["total"]["volume_mm3"].as_f64().unwrap();
        let at_15 = volume(&mut s);
        assert!((at_15 - 750.0 * PI * PI).abs() < 2.0, "{at_15}");
        s.execute("parameters.change", &json!({"name":"w","expression":"-5 mm"})).unwrap();
        assert!(s.model.result(feature).unwrap().error.is_none());
        let at_20 = volume(&mut s);
        assert!((at_20 / at_15 - 20.0 / 15.0).abs() < 1e-4, "{at_15} {at_20}");
    }

    #[test]
    fn form_revolve_in_an_inch_design_reads_a_stated_axis_as_a_revolve_does() {
        // In a design in inches, the rectangle from 10 to 20 mm beside the vertical of the XZ
        // plane, 20 mm down it, about the line up Z stated through [-10, 0, 0]. Points are given
        // in millimetres whatever the design's unit, sketch points and a Revolve's axis origin
        // alike (a Revolve reads the bare -10 as -10 mm, not -254): a ring 20 to 30 mm round
        // x = -10, so x -40..20, y -30..30, z -20..0. The Form reads the line as the Revolve
        // does, in its preview (its controls 15 to 35 mm off that axis, where -254 would put
        // them 264 to 284 off) and once finished (its body in the Revolve's box).
        let mut s = Session::default();
        s.execute("document.units", &json!({"units":"in"})).unwrap();
        let sketch = sketched(&mut s, "XZ", "Section", &[("sketch.rectangle.two_point", json!({"p0":[10,0],"p1":[20,20]}))]);
        let axis = json!({"origin":[-10,0,0],"dir":[0,0,1]});
        s.execute("solid.revolve", &json!({"sketch":sketch,"axis":axis,"body_name":"Solid"})).unwrap();
        let solid = boxed(&mut s, "Solid", true);
        assert!(near(solid, [[-40.0, -30.0, -20.0], [20.0, 30.0, 0.0]]), "{solid:?}");
        s.execute("form.revolve", &json!({"sketch":sketch,"axis":axis,"segments":12})).unwrap();
        let from_axis = |p: &Vec3| ((p.x + 10.0) * (p.x + 10.0) + p.y * p.y).sqrt();
        let controls = s.forms_prototype.as_ref().unwrap().control_positions();
        assert!(controls.iter().all(|p| (15.0..35.0).contains(&from_axis(p))), "{controls:?}");
        s.execute("form.prototype.commit", &json!({"name":"Ring","tolerance":0.01})).unwrap();
        let form = boxed(&mut s, "Solid", false);
        assert!(near(form, solid), "{form:?} {solid:?}");
    }

    #[test]
    fn form_revolve_in_a_placed_component_takes_its_axis_in_the_world_and_keeps_it_in_the_component() {
        // A 20 mm cube at the origin, a parameter `w` of 0 mm, and the Form's component, which
        // stands 100 mm along X, a quarter turned about Z. The index of the cube's upright edge
        // at x = 20, y = 0.
        let placed = |s: &mut Session| {
            let profile = cube(s);
            s.execute("parameters.change", &json!({"name":"w","expression":"0 mm"})).unwrap();
            let author = s.execute("component.create", &json!({"name":"Author","grounded":false})).unwrap();
            let stand = json!({"occurrence":author["occurrence"],"translate":[100,0,0],"angle":"90 deg","axis":[0,0,1],"capture":true});
            s.execute("occurrence.move", &stand).unwrap();
            profile
        };
        let saved = |s: &Session, feature: u64| {
            serde_json::to_value(s.doc.feature(feature).unwrap()).unwrap()["definition"]["pipe"]["generator"]["revolve"]["axis"].clone()
        };
        let point = |at: &Value| [0, 1, 2].map(|i| at[i].as_f64().unwrap_or_else(|| panic!("{at}")));
        let close = |at: [f64; 3], to: [f64; 3]| at.iter().zip(to).all(|(a, b)| (a - b).abs() < 1e-9);
        // The sleeve about the world's Z axis: 20 mm to every side and 20 mm up.
        let want = [[-20.0, -20.0, 0.0], [20.0, 20.0, 20.0]];
        // That edge about the world's Z axis: picked as the cube's edge on it, stated, and
        // stated through a point that follows `w`.
        for given in [json!({"edge":[0,0,10]}), json!({"origin":[0,0,0],"dir":[0,0,1]}), json!({"origin":["w",0,0],"dir":[0,0,1]})] {
            let mut s = Session::default();
            let profile = placed(&mut s);
            // Sixteen rings of controls 20.52 mm from the world's Z axis.
            s.execute("form.revolve", &json!({"body":"Support","edges":[profile],"axis":given,"segments":2})).unwrap();
            let controls = s.forms_prototype.as_ref().unwrap().control_positions();
            assert_eq!(controls.len(), 16 * 3);
            assert!(controls.iter().all(|p| ((p.x * p.x + p.y * p.y).sqrt() - 20.52).abs() < 0.01), "{given}: {controls:?}");
            let feature = s.execute("form.prototype.commit", &json!({"name":"Sleeve","tolerance":0.01})).unwrap()["feature"].as_u64().unwrap();
            // The design keeps the axis in the component, as it keeps a Revolve's: taken there
            // from the world once, as a new feature's geometry is.
            let axis = saved(&s, feature);
            let mut once = crate::cmd::features::axis_param(&s, 0, &json!({"axis":given}), "form.revolve").unwrap();
            once.transform_geometry(&crate::doc::mat_inverse(&s.active_component_frame()).unwrap());
            let once = serde_json::to_value(&once).unwrap();
            // The world's origin lies 100 mm along the component's Y, and Z is its own: there
            // the stated line goes through, and there the edge was picked, 10 mm up.
            if given.get("edge").is_some() {
                assert_eq!((&axis["type"], &axis["geo"]["name"]), (&once["type"], &once["geo"]["name"]), "{axis}");
                assert!(close(point(&axis["geo"]["at"]), [0.0, 100.0, 10.0]), "{axis}");
            } else {
                assert_eq!(axis, once, "{given}");
                assert_eq!(axis["dir"], json!([0.0, 0.0, 1.0]), "{axis}");
                if given["origin"][0].is_number() {
                    assert!(close(point(&axis["origin"]), [0.0, 100.0, 0.0]), "{axis}");
                }
            }
            let sleeve = boxed(&mut s, "Support", false);
            assert!(near(sleeve, want), "{given}: {sleeve:?}");
            // An edit session has the axis where the design has it, and finishing leaves it
            // there: a stated line to the letter, the pick of an edge where it was.
            s.execute("form.edit", &json!({"feature":feature})).unwrap();
            s.execute("form.revolve", &json!({"around":24})).unwrap();
            let controls = s.forms_prototype.as_ref().unwrap().control_positions();
            assert_eq!(controls.len(), 24 * 3);
            // With 24 around, 20 x 6 / (4 + 2 cos 15 deg) = 20 x 1.011488 = 20.23 mm.
            assert!(controls.iter().all(|p| ((p.x * p.x + p.y * p.y).sqrt() - 20.23).abs() < 0.01), "{given}: {controls:?}");
            s.execute("form.prototype.commit", &json!({"tolerance":0.01})).unwrap();
            let again = saved(&s, feature);
            if given.get("edge").is_some() {
                assert!(close(point(&again["geo"]["at"]), [0.0, 100.0, 10.0]), "{again}");
            } else {
                assert_eq!(again, axis, "{given}");
            }
            let sleeve = boxed(&mut s, "Support", false);
            assert!(near(sleeve, want), "{given}: {sleeve:?}");
            // With `w` at 5 mm the axis stands at x = 5 in the world, 15 mm from the edge.
            if given["origin"][0].is_string() {
                s.execute("parameters.change", &json!({"name":"w","expression":"5 mm"})).unwrap();
                assert!(s.model.result(feature).unwrap().error.is_none());
                let sleeve = boxed(&mut s, "Support", false);
                assert!(near(sleeve, [[-10.0, -15.0, 0.0], [20.0, 15.0, 20.0]]), "{sleeve:?}");
            }
        }
        // A Form finished into a new component becomes a feature of that one, and its stated
        // axis goes there with it by way of the world, where the sleeve stays.
        let mut s = Session::default();
        let profile = placed(&mut s);
        s.execute("form.revolve", &json!({"body":"Support","edges":[profile],"axis":{"origin":[0,0,0],"dir":[0,0,1]},"segments":2})).unwrap();
        let author = s.forms_prototype.as_ref().unwrap().authoring_component;
        let finish = json!({"name":"Sleeve","tolerance":0.01,"operation":"new_component"});
        let feature = s.execute("form.prototype.commit", &finish).unwrap()["feature"].as_u64().unwrap();
        assert_ne!(s.doc.feature(feature).unwrap().component, author);
        assert_eq!(saved(&s, feature)["type"], "line");
        let sleeve = boxed(&mut s, "Support", false);
        assert!(near(sleeve, want), "{sleeve:?}");
    }

    #[test]
    fn form_revolve_follows_the_line_of_another_sketch_the_construction_axis_or_the_edge_it_turns_about() {
        // The tube of radius 5 at 15 mm from the origin of the XY plane, about a line along Y at
        // x = -w: the line `middle` of another sketch, which stands up that sketch's vertical, a
        // construction axis on that line, and the edge of a block whose end is there on the XY
        // plane. The ring's volume goes with the way of the tube's centre round the axis: 20 mm
        // from it with w = 5 mm, and 25 mm, 25 / 20 of that, with w = 10 mm. Its widest circle,
        // of radius w + 20, reaches out to x = 20 either way, back to x = -2w - 20, and as far to
        // each side of the XY plane as its radius.
        let ring = |w: f64| [[-2.0 * w - 20.0, -5.0, -w - 20.0], [20.0, 5.0, w + 20.0]];
        for through in ["line", "construction axis", "edge"] {
            let mut s = Session::default();
            s.execute("parameters.change", &json!({"name":"w","expression":"5 mm"})).unwrap();
            let tube = sketched(&mut s, "XY", "Tube", &[("sketch.circle.center", json!({"center":[15,0],"radius":5,"id":"rim"}))]);
            let draw = [
                ("sketch.line", json!({"points":[[-5,-5],[-5,5]],"ids":["middle"],"construction":true})),
                ("sketch.constraint.vertical", json!({"line":"middle"})),
                ("sketch.dimension", json!({"entities":["origin","middle.start"],"type":"horizontal","value":"w"})),
            ];
            let centre = sketched(&mut s, "XY", "Centre", &draw);
            let axis = match through {
                "line" => json!({"sketch":centre,"curve":"middle"}),
                "construction axis" => {
                    s.execute("construct.axis.edge", &json!({"edge":{"sketch":"Centre","curve":"middle"},"name":"Hinge"})).unwrap();
                    json!("Hinge")
                }
                _ => {
                    let block = json!({"corner":[-40,-10,0],"length":"40 mm - w","width":20,"height":10,"body_name":"Support"});
                    s.execute("solid.box", &block).unwrap();
                    json!({"edge":[-5,0,0]})
                }
            };
            s.execute("form.revolve", &json!({"sketch":tube,"axis":axis})).unwrap();
            let feature = s.execute("form.prototype.commit", &json!({"name":"Ring","tolerance":0.01})).unwrap()["feature"].as_u64().unwrap();
            let volume = |s: &mut Session| {
                let m = measured(s);
                m["bodies"].as_array().unwrap().iter().find(|b| b["name"] != "Support").unwrap()["volume_mm3"].as_f64().unwrap()
            };
            let at_20 = volume(&mut s);
            let made = boxed(&mut s, "Support", false);
            assert!(near(made, ring(5.0)), "{through}: {made:?}");
            s.execute("parameters.change", &json!({"name":"w","expression":"10 mm"})).unwrap();
            assert!(s.model.result(feature).unwrap().error.is_none(), "{through}");
            let at_25 = volume(&mut s);
            assert!((at_25 / at_20 - 1.25).abs() < 1e-4, "{through}: {at_20} {at_25}");
            let moved = boxed(&mut s, "Support", false);
            assert!(near(moved, ring(10.0)), "{through}: {moved:?}");
        }
    }

    #[test]
    fn form_revolve_in_a_component_follows_the_axis_sketch_of_another_as_either_component_moves() {
        // In the component Axle, the line `middle` up the vertical of a sketch, and in the
        // component Part, the tube of radius 5 at 15 mm from the origin of Part's XY plane, turned
        // about that line; both components are placed where the top level is. Part moved 5 mm
        // along X carries the tube 20 mm from the line, and Axle moved 5 mm back takes the line
        // 25 mm from it: the ring is 20 / 15 and then 25 / 15 of what it was, and reaches as far
        // to every side of the line.
        let mut s = Session::default();
        let axle = s.execute("component.create", &json!({"name":"Axle","parent":"root","grounded":false})).unwrap();
        let centre = sketched(&mut s, "XY", "Centre", &[("sketch.line", json!({"points":[[0,-5],[0,5]],"ids":["middle"],"construction":true}))]);
        let part = s.execute("component.create", &json!({"name":"Part","parent":"root","grounded":false})).unwrap();
        let tube = sketched(&mut s, "XY", "Tube", &[("sketch.circle.center", json!({"center":[15,0],"radius":5,"id":"rim"}))]);
        s.execute("form.revolve", &json!({"sketch":tube,"axis":{"sketch":centre,"curve":"middle"}})).unwrap();
        let feature = s.execute("form.prototype.commit", &json!({"name":"Ring","tolerance":0.01})).unwrap()["feature"].as_u64().unwrap();
        let volume = |s: &mut Session| measured(s)["total"]["volume_mm3"].as_f64().unwrap();
        let at_15 = volume(&mut s);
        let around = |s: &mut Session| {
            let m = measured(s);
            let body = &m["bodies"][0];
            ["min", "max"].map(|corner| [0, 1, 2].map(|axis| body["bbox"][corner][axis].as_f64().unwrap()))
        };
        assert_eq!(measured(&mut s)["bodies"].as_array().unwrap().len(), 1);
        assert!(near(around(&mut s), [[-20.0, -5.0, -20.0], [20.0, 5.0, 20.0]]));
        s.execute("component.activate", &json!({"component":0})).unwrap();
        for (moved, by, way, line) in [(&part, 5, 20.0, 0.0), (&axle, -5, 25.0, -5.0)] {
            s.execute("occurrence.move", &json!({"occurrence":moved["occurrence"],"translate":[by,0,0]})).unwrap();
            assert!(s.model.result(feature).unwrap().error.is_none());
            let now = volume(&mut s);
            assert!((now / at_15 - way / 15.0).abs() < 1e-4, "{way}: {at_15} {now}");
            let ring = around(&mut s);
            let reach = way + 5.0;
            assert!(near(ring, [[line - reach, -5.0, -reach], [line + reach, 5.0, reach]]), "{way}: {ring:?}");
        }
    }

    #[test]
    fn form_revolve_about_an_edge_of_a_jointed_component_reads_it_where_the_joint_puts_it() {
        // The component Arm holds a 20 mm cube at its origin, on a revolute joint about Z there.
        // The rectangle 10 mm wide about the vertical of the XZ plane, which is down Z, and 20 mm
        // along it, turned about the cube's upright edge at x = 20, y = 0, is a ring from 15 to
        // 25 mm round that edge. The joint turned half round takes the edge to x = -20, and the
        // ring with it. A design evaluated afresh makes the same ring.
        let mut s = Session::default();
        s.execute("component.create", &json!({"name":"Arm","grounded":false})).unwrap();
        s.execute("solid.box", &json!({"length":20,"width":20,"height":20,"body_name":"Support"})).unwrap();
        s.execute("component.activate", &json!({"component":0})).unwrap();
        let pivot = json!({"type":"revolute","name":"Pan","a":0,"b":"Arm","at":{"occurrence":0,"point":[0,0,0],"z":[0,0,1]}});
        s.execute("joint.as_built", &pivot).unwrap();
        let sketch = sketched(&mut s, "XZ", "Section", &[("sketch.rectangle.two_point", json!({"p0":[-5,0],"p1":[5,20]}))]);
        s.execute("form.revolve", &json!({"sketch":sketch,"axis":{"edge":[20,0,10]},"segments":12})).unwrap();
        let feature = s.execute("form.prototype.commit", &json!({"name":"Ring","tolerance":0.01})).unwrap()["feature"].as_u64().unwrap();
        let ring = boxed(&mut s, "Support", false);
        assert!(near(ring, [[-5.0, -25.0, -20.0], [45.0, 25.0, 0.0]]), "{ring:?}");
        s.execute("joint.drive", &json!({"joint":"Pan","value":180,"quiet":true})).unwrap();
        assert!(s.model.result(feature).unwrap().error.is_none(), "{:?}", s.model.result(feature));
        let ring = boxed(&mut s, "Support", false);
        assert!(near(ring, [[-45.0, -25.0, -20.0], [5.0, 25.0, 0.0]]), "{ring:?}");
        let mut fresh = crate::doc::Model::new();
        fresh.evaluate(&s.doc);
        assert!(fresh.result(feature).unwrap().error.is_none(), "{:?}", fresh.result(feature));
        let bounds = |model: &crate::doc::Model| model.state().bodies.iter().find(|b| b.feature == feature).unwrap().body.exact_bounds().unwrap();
        let (now, afresh) = (bounds(&s.model), bounds(&fresh));
        assert!(now.min.dist(afresh.min) < 1e-6 && now.max.dist(afresh.max) < 1e-6, "{now:?} {afresh:?}");
    }

    /// An edge of one placement of a component (`placed_edge`, as a Coil's axis is picked) is
    /// placed once. The component Arm holds a 20 mm cube at its origin and stands 30 mm along X,
    /// so the cube's upright edge at x = 20, y = 0 is at x = 50 in the design. The rectangle 10 mm
    /// wide about the vertical of the XZ plane, which is down Z, and 20 mm along it, turned about
    /// that edge, is the ring from 45 to 55 mm round it: x from -5 to 105 and y from -55 to 55.
    /// The edge picked in the design and picked on the placement give the same ring. The Form
    /// read the placed edge in a model already in its frame and placed it a second time, about
    /// x = 80.
    #[test]
    fn form_revolve_about_an_edge_of_a_placement_reads_it_where_the_placement_puts_it() {
        use crate::doc::construct::GeoRef;
        let mut s = Session::default();
        let made = s.execute("component.create", &json!({"name":"Arm","grounded":false})).unwrap();
        let occurrence = made["occurrence"].as_u64().unwrap();
        let edge = cube(&mut s);
        let name = crate::doc::naming::edge_names(s.model.state().body("Support").unwrap())[edge].clone();
        s.execute("component.activate", &json!({"component":0})).unwrap();
        s.execute("occurrence.move", &json!({"occurrence":occurrence,"translate":[30,0,0]})).unwrap();
        let sketch = sketched(&mut s, "XZ", "Section", &[("sketch.rectangle.two_point", json!({"p0":[-5,0],"p1":[5,20]}))]);
        s.execute("form.revolve", &json!({"sketch":sketch,"axis":{"edge":[50,0,10]},"segments":12})).unwrap();
        let feature = s.execute("form.prototype.commit", &json!({"name":"Ring","tolerance":0.01})).unwrap()["feature"].as_u64().unwrap();
        let want = [[-5.0, -55.0, -20.0], [105.0, 55.0, 0.0]];
        let ring = boxed(&mut s, "Support", false);
        assert!(near(ring, want), "picked in the design: {ring:?}");
        let placed = crate::doc::AxisRef::Model {
            geo: GeoRef::PlacedEdge { body: "Support".into(), path: vec![occurrence], author_path: Vec::new(), at: Vec3::new(20.0, 0.0, 10.0), name },
        };
        let Some(crate::doc::FeatureKind::Form { definition, .. }) = s.doc_mut().feature_mut(feature).map(|f| &mut f.kind) else { panic!("no Form") };
        *definition.pipe.as_deref_mut().and_then(Pipe::axis_mut).unwrap() = placed;
        s.refresh();
        assert!(s.model.result(feature).unwrap().error.is_none(), "{:?}", s.model.result(feature));
        let ring = boxed(&mut s, "Support", false);
        assert!(near(ring, want), "picked on the placement: {ring:?}");
        // Edit Form rebuilds the cage about the same edge: the one saved, built about the edge
        // picked in the design.
        let Some(crate::doc::FeatureKind::Form { definition, .. }) = s.doc.feature(feature).map(|f| &f.kind) else { panic!("no Form") };
        let saved = definition.cage.points.clone();
        s.execute("form.edit", &json!({"feature":feature})).unwrap();
        let reopened = open_form(&s).cage.points;
        assert_eq!(reopened.len(), saved.len());
        assert!(reopened.iter().zip(&saved).all(|(a, b)| a.dist(*b) < 1e-6), "{:?} {:?}", reopened.first(), saved.first());
        s.execute("form.prototype.commit", &json!({"tolerance":0.01})).unwrap();
        let ring = boxed(&mut s, "Support", false);
        assert!(near(ring, want), "finished again: {ring:?}");
        // Moved 40 mm back, the placement puts the edge at x = 10, and the section from 5 to
        // 15 mm beside it turns from x = -5 to 25. Placed twice over (x = 0), the edge would
        // run through the section, and Check, Edit Form and Finish would refuse it.
        s.execute("occurrence.move", &json!({"occurrence":occurrence,"translate":[-40,0,0]})).unwrap();
        let want = [[-5.0, -15.0, -20.0], [25.0, 15.0, 0.0]];
        let ring = boxed(&mut s, "Support", false);
        assert!(near(ring, want), "placement moved: {ring:?}");
        s.execute("form.edit", &json!({"feature":feature})).unwrap();
        let checked: crate::schema::forms_prototype::ValidationReply =
            serde_json::from_value(s.execute("form.prototype.validate", &json!({"tolerance":0.01})).unwrap()).unwrap();
        assert_eq!(checked.conversion.status, crate::schema::forms_prototype::CheckStatus::Passed, "{:?}", checked.conversion.message);
        s.execute("form.prototype.commit", &json!({"tolerance":0.01})).unwrap();
        let ring = boxed(&mut s, "Support", false);
        assert!(near(ring, want), "finished after the move: {ring:?}");
    }

    #[test]
    fn form_revolve_takes_the_axis_of_a_round_face_and_the_origin_axis_of_a_component_and_follows_it() {
        // The rectangle from 10 to 20 mm beside the vertical of the XZ plane, about the line up
        // Z through x = -5: picked on the round face of a pin of radius 3 about it, and as the Z
        // axis of the component Pivot moved 5 mm back along X. Each makes the cage the stated
        // line makes, and is saved as a Revolve saves it.
        let mut s = Session::default();
        let sketch = ring_section(&mut s);
        s.execute("solid.cylinder", &json!({"base":[-5,0,0],"radius":3,"height":20,"body_name":"Pin"})).unwrap();
        let pivot = s.execute("component.create", &json!({"name":"Pivot","grounded":false,"activate":false})).unwrap();
        let back = json!({"occurrence":pivot["occurrence"],"translate":[-5,0,0]});
        s.execute("occurrence.move", &back).unwrap();
        s.execute("form.revolve", &json!({"sketch":sketch,"axis":{"origin":[-5,0,0],"dir":[0,0,1]},"segments":12})).unwrap();
        let stated = open_form(&s).cage;
        for (axis, kind) in [(json!({"face":[-2,0,10]}), "face"), (json!(format!("o:{}/origin/Z", pivot["occurrence"])), "datum")] {
            let reply = s.execute("form.revolve", &json!({"axis":axis})).unwrap();
            let saved = &reply["pipe"]["generator"]["revolve"]["axis"];
            assert_eq!((&saved["type"], &saved["geo"]["type"]), (&json!("model"), &json!(kind)), "{saved}");
            let cage = open_form(&s).cage;
            assert!(cage.points.iter().zip(&stated.points).all(|(a, b)| a.dist(*b) < 1e-9), "{axis}");
        }
        // Finished about Pivot's axis, the ring reaches from 15 to 25 mm from it, and from 20 to
        // 30 mm when Pivot moves another 5 mm back.
        s.execute("form.prototype.commit", &json!({"name":"Ring","tolerance":0.01})).unwrap();
        let ring = boxed(&mut s, "Pin", false);
        assert!(near(ring, [[-30.0, -25.0, -20.0], [20.0, 25.0, 0.0]]), "{ring:?}");
        s.execute("occurrence.move", &back).unwrap();
        let ring = boxed(&mut s, "Pin", false);
        assert!(near(ring, [[-40.0, -30.0, -20.0], [20.0, 30.0, 0.0]]), "{ring:?}");
    }

    #[test]
    fn form_revolve_refuses_a_profile_whose_curve_swings_across_the_axis_and_turns_it_further_out() {
        // A rectangle 10 mm wide and 20 mm high with its corners rounded to 1 mm, its inner side
        // 0.05 mm from the Z axis. Sixteen segments lie 3.6 mm apart along its outline, and the
        // curve through them swings past them: beside the inner side it reaches across the axis,
        // and the body would pass through the 0.1 mm hole it leaves round the axis.
        let rounded = |s: &mut Session, inner: f64| {
            let draw = [("sketch.rectangle.rounded", json!({"p0":[inner,0],"p1":[inner + 10.0,20],"radius":1}))];
            sketched(s, "XZ", "Section", &draw)
        };
        let mut s = Session::default();
        let sketch = rounded(&mut s, 0.05);
        let error = s.execute("form.revolve", &json!({"sketch":sketch,"axis":"Z"})).unwrap_err().to_string();
        assert!(error.contains("swings onto or across the axis") && error.contains("use more segments along the profile"), "{error}");
        assert!(s.forms_prototype.is_none());
        // The same outline from 2 to 12 mm from the axis turns into a closed ring.
        let mut s = Session::default();
        let sketch = rounded(&mut s, 2.0);
        s.execute("form.revolve", &json!({"sketch":sketch,"axis":"Z"})).unwrap();
        s.execute("form.prototype.commit", &json!({"name":"Ring","tolerance":0.01})).unwrap();
        let m = measured(&mut s);
        assert_eq!(m["bodies"][0]["closed"], true, "{m}");
    }

    #[test]
    fn form_revolve_refuses_what_is_no_axis_and_no_profile_beside_it() {
        let mut s = Session::default();
        let draw = [
            ("sketch.line", json!({"points":[[0,-10],[0,10]],"ids":["axis"]})),
            ("sketch.arc.center_point", json!({"center":[0,0],"start":[0,-10],"end":[0,10],"id":"arc"})),
            ("sketch.line", json!({"points":[[-5,30],[10,40]],"ids":["across"]})),
            ("sketch.line", json!({"points":[[30,0],[30,10]],"ids":["far"]})),
        ];
        let sketch = sketched(&mut s, "XZ", "Shapes", &draw);
        let refused = |s: &mut Session, request: Value| {
            let error = s.execute("form.revolve", &request).unwrap_err().to_string();
            assert!(s.forms_prototype.is_none(), "{request}");
            error
        };
        let arc = json!({"sketch":sketch,"curves":["arc"]});
        let with = |extra: Value| {
            let mut request = arc.clone();
            request.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            request
        };
        // The axis: none, nothing a Revolve takes, a point without a direction and a direction
        // of no length, a sketch and an edge that are not there, a line that is not, a curve
        // that is no line, and an axis and a line that do not lie in the sketch plane.
        assert!(refused(&mut s, arc.clone()).contains("select the axis to turn the profile about"));
        for (axis, why) in [
            (json!(5), "`axis` must be a sketch line id, x, y (sketch axes), X, Y, Z, a construction axis, {origin, dir} or {edge|face: [x,y,z]}"),
            (json!({"origin":[0,0,5]}), "axis needs `dir`"),
            (json!({"dir":[0,0,0]}), "revolve axis has no direction"),
            (json!({"sketch":999,"curve":"axis"}), "no sketch `999`"),
            (json!({"edge":[50,50,50]}), "`axis`: no edge at [50, 50, 50]"),
            (json!("gone"), "unknown sketch line `gone`"),
            (json!("arc"), "`arc` is not a line"),
            (json!("Y"), "the Y axis does not lie in the sketch plane"),
            (json!({"origin":[0,5,0],"dir":[0,0,1]}), "the revolve axis does not lie in the sketch plane"),
        ] {
            let error = refused(&mut s, with(json!({"axis":axis})));
            assert!(error.contains(why), "{axis}: {error}");
        }
        // The profile: none, across the axis, two runs beside it, on the axis.
        assert!(refused(&mut s, json!({"axis":"axis"})).contains("select a sketch or CAD edge profile for the revolve"));
        assert!(refused(&mut s, json!({"sketch":sketch,"curves":["across"],"axis":"axis"})).contains("one half-plane beside the axis"));
        let two = refused(&mut s, json!({"sketch":sketch,"curves":["arc","far"],"axis":"axis"}));
        assert!(two.contains("a Form Revolve profile is one chain of curves") && two.contains("2 separate runs"), "{two}");
        assert!(refused(&mut s, json!({"sketch":sketch,"curves":["axis"],"axis":"axis"})).contains("the profile lies on the axis"));
        // The settings.
        for wrong in
            [json!({"angle":0}), json!({"angle":400}), json!({"segments":0}), json!({"around":2}), json!({"around":257}), json!({"corner_angle":0})]
        {
            let mut request = with(json!({"axis":"axis"}));
            request.as_object_mut().unwrap().extend(wrong.as_object().unwrap().clone());
            assert!(refused(&mut s, request).contains("0.001 to 360 degrees either way"));
        }
        // One segment around the axis for three quarters of a turn of the line beside it.
        let wide = refused(&mut s, json!({"sketch":sketch,"curves":["far"],"axis":"axis","angle":270,"around":1}));
        assert!(
            wide.contains("each segment around the axis must span less than a half turn") && wide.contains("use more segments around the axis"),
            "{wide}"
        );
        // Two segments between two ends on the axis; closed ends on a part of a turn of the half disc.
        assert!(refused(&mut s, with(json!({"axis":"axis","segments":2}))).contains("needs at least 3 segments"));
        let half_disc = json!({"sketch":sketch,"curves":["arc","axis"],"axis":"axis","angle":180});
        assert!(refused(&mut s, half_disc).contains("closed ends need a profile that stays off the axis"));
        // The arc with the line on the axis is the half disc, and the arc alone makes the same Form.
        s.execute("form.revolve", &json!({"sketch":sketch,"curves":["arc","axis"],"axis":"axis"})).unwrap();
        let whole = open_form(&s).cage;
        s.execute("form.prototype.close", &json!({})).unwrap();
        s.execute("form.revolve", &with(json!({"axis":"axis"}))).unwrap();
        assert_eq!(open_form(&s).cage, whole);
    }
}
