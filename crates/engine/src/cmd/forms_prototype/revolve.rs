//! Form Revolve: a profile of sketch curves or CAD edges turned about an axis becomes an editable
//! cage. The Form keeps its source the way a Form Pipe does, with the turn and its axis as its
//! generator.
use super::pipe::{Authoring, Wording, authoring, install, pick_source, sculpted};
use super::*;
use crate::doc::forms::{Generator, Pipe, PipeSource, Revolve, RevolveAxis};
use solidcraft_feature_forms::pipe_network::PipeSettings;
use solidcraft_kernel::api::Vec3;

const WORDING: Wording = Wording { tool: "Form Revolve", made: "a revolved Form", noun: "profile", source: "profile", purpose: "revolve" };

fn error(message: &str) -> EngineError {
    EngineError::Other(message.into())
}

/// The axis a request names, in the author's frame as the source is, or `old`, the open Form's,
/// when it names none. A sketch line is one of the profile's sketch unless the request names
/// another sketch, and an edge one of the profile's body unless it names another body. A stated
/// line is given in world coordinates, which `to_author` carries into the author's frame.
fn pick_axis(
    authoring: &Authoring,
    args: &params::Revolve,
    source: &PipeSource,
    old: Option<RevolveAxis>,
    to_author: &crate::doc::Mat,
) -> Result<RevolveAxis> {
    let sketched = args.axis_curve.is_some() || args.axis_sketch.is_some();
    let edged = args.axis_edge.is_some() || args.axis_body.is_some();
    let stated = args.axis_direction.is_some() || args.axis_origin.is_some();
    let state = &authoring.state;
    match (sketched, edged, stated) {
        (false, false, false) => old.ok_or_else(|| error("select the axis to turn the profile about")),
        (true, false, false) => {
            let curve = args.axis_curve.clone().ok_or_else(|| error("name the line of the axis sketch: axis_curve"))?;
            let of_profile = match source {
                PipeSource::Sketch { sketch, .. } => Some(sketch.0),
                PipeSource::Edges { .. } => None,
            };
            let sketch = args.axis_sketch.or(of_profile).ok_or_else(|| error("name the sketch of the axis line: axis_sketch"))?;
            let solved = state
                .sketches
                .iter()
                .find(|solved| solved.feature == sketch)
                .ok_or_else(|| error("the revolve axis sketch is missing or follows the edited Form"))?;
            Ok(RevolveAxis::Curve(PipeSource::from_sketch(solved, &[curve])?))
        }
        (false, true, false) => {
            let edge = args.axis_edge.ok_or_else(|| error("name the edge of the axis body: axis_edge"))?;
            let of_profile = match source {
                PipeSource::Edges { body, .. } => Some(body.0.clone()),
                PipeSource::Sketch { .. } => None,
            };
            let name = args.axis_body.clone().or(of_profile).ok_or_else(|| error("name the body of the axis edge: axis_body"))?;
            let body = state.body(&name).ok_or_else(|| error("the revolve axis body is missing or follows the edited Form"))?;
            Ok(RevolveAxis::Curve(PipeSource::from_edges(body, &[edge])?))
        }
        (false, false, true) => {
            let [x, y, z] = args.axis_direction.ok_or_else(|| error("a stated axis needs a direction"))?;
            let [a, b, c] = args.axis_origin.unwrap_or_default();
            let mut axis = RevolveAxis::Line { origin: Vec3::new(a, b, c), direction: Vec3::new(x, y, z) };
            axis.validate()?;
            axis.transform_picks(to_author);
            Ok(axis)
        }
        _ => Err(error("name one axis: a sketch line, a CAD edge or a line through a point")),
    }
}

pub(super) fn create(s: &mut Session, p: &Value) -> Result<Value> {
    let args: params::Revolve = parse(p)?;
    let authoring = authoring(s, &WORDING)?;
    let to_author = crate::kernel::affine::inverse(&authoring.frame).map_err(|_| error("the pipe author frame is not invertible"))?;
    let current = s.forms_prototype.as_ref();
    let existing = current.and_then(|f| f.pipe.as_deref());
    let source = pick_source(&authoring, &WORDING, args.sketch, args.curves.clone(), args.body.clone(), args.edges.clone())?;
    let old = existing.and_then(|pipe| match &pipe.generator {
        Some(Generator::Revolve(revolve)) => Some(revolve),
        _ => None,
    });
    // The open Form's axis in the author's frame, as `authoring` has its source.
    let old_axis = old.map(|revolve| {
        let mut axis = revolve.axis.clone();
        axis.transform_picks(&to_author);
        axis
    });
    let axis = pick_axis(&authoring, &args, &source, old_axis.clone(), &to_author)?;
    let mut settings = old.map(|revolve| revolve.settings.clone()).unwrap_or_default();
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
        let unchanged = old.is_some_and(|old| old.settings == settings)
            && authoring.old_source.as_ref() == Some(&source)
            && old_axis.as_ref().is_some_and(|old| old.same(&axis));
        if unchanged {
            return Ok(current.map_or_else(|| json!({"active":false}), |f| f.inspect()));
        }
        return Err(sculpted(existing));
    }
    let (origin, direction) = axis.line(&authoring.state)?;
    let pipe = Pipe { source, settings: PipeSettings::default(), follow_path: true, generator: Some(Generator::Revolve(Revolve { axis, settings })) };
    let built = pipe.rebuild(&authoring.state)?;
    // The nominal size of the Form: how far its controls reach from the axis.
    let size = cad_geom::cage_profile::reach_from_axis(&built.cage.points, origin, direction).max(0.1);
    install(s, &authoring.frame, pipe, built, size)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::forms::Definition;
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
        let reply = s.execute("form.revolve", &json!({"sketch":sketch,"axis_curve":"axis"})).unwrap();
        assert_eq!(
            reply["pipe"]["generator"]["revolve"]["settings"],
            json!({"angle":360.0,"symmetric":false,"segments":16,"around":16,"corner_angle":30.0,"caps":true})
        );
        assert_eq!(reply["pipe"]["generator"]["revolve"]["axis"], json!({"curve":{"kind":"sketch","sketch":sketch,"curves":["axis"]}}));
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
        assert_eq!(pipe["generator"]["revolve"]["axis"]["curve"]["curves"], json!(["axis"]), "{record}");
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
        for (command, request) in
            [("form.revolve", json!({"around":24})), ("form.revolve", json!({"axis_direction":[0,0,1]})), ("form.pipe", json!({}))]
        {
            let error = s.execute(command, &request).unwrap_err().to_string();
            assert!(error.contains("changing a sculpted revolve requires explicit regeneration from its profile"), "{command}: {error}");
            assert_eq!(open_form(&s), sculpted);
        }
        // The unchanged request is accepted and changes nothing, with the axis named or kept.
        s.execute("form.revolve", &json!({"sketch":sketch,"axis_curve":"axis"})).unwrap();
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

    #[test]
    fn form_revolve_turns_a_closed_profile_into_a_ring_and_a_part_of_one_with_closed_ends() {
        let mut s = Session::default();
        let sketch = ring_section(&mut s);
        let before = s.doc.clone();
        s.execute("form.prototype.create", &json!({})).unwrap();
        let primitive = open_form(&s);
        // The panel's preview stages the turn and Cancel restores the primitive.
        let request = json!({"sketch":sketch,"axis_curve":"axis","segments":12});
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
        s.execute("form.revolve", &json!({"sketch":sketch,"axis_curve":"axis","angle":90,"symmetric":true,"segments":12,"around":4})).unwrap();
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
        s.execute("form.revolve", &json!({"sketch":sketch,"axis_curve":"axis","angle":90,"segments":12,"around":4,"caps":false})).unwrap();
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
        let reply = s.execute("form.revolve", &json!({"sketch":sketch,"axis_direction":[0,2,0]})).unwrap();
        assert_eq!(reply["pipe"]["generator"]["revolve"]["axis"], json!({"line":{"origin":[0.0,0.0,0.0],"direction":[0.0,2.0,0.0]}}));
        // Without an axis the open Form keeps the one it has, and its other settings.
        let reply = s.execute("form.revolve", &json!({"around":32})).unwrap();
        assert_eq!(reply["pipe"]["generator"]["revolve"]["axis"]["line"]["direction"], json!([0.0, 2.0, 0.0]));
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
        let (axis, profile, across) = (upright(0.0, 0.0), upright(20.0, 0.0), upright(20.0, 20.0));
        s.execute("form.revolve", &json!({"body":"Support","edges":[profile],"axis_edge":axis,"segments":2})).unwrap();
        // Sixteen rings of three controls, 20 x 1.026034 = 20.52 mm from the edge at x = y = 0.
        let cage = open_form(&s).cage;
        assert_eq!((cage.points.len(), cage.faces.len()), (16 * 3, 16 * 2));
        let form = s.forms_prototype.as_ref().unwrap();
        assert!(form.control_positions().iter().all(|p| ((p.x * p.x + p.y * p.y).sqrt() - 20.52).abs() < 0.01));
        // The axis may be an edge of another body, named with it; here of the same one.
        s.execute("form.revolve", &json!({"axis_body":"Support","axis_edge":across})).unwrap();
        let form = s.forms_prototype.as_ref().unwrap();
        let from_edge = |p: &Vec3| ((p.x - 20.0) * (p.x - 20.0) + (p.y - 20.0) * (p.y - 20.0)).sqrt();
        assert!(form.control_positions().iter().all(|p| (from_edge(p) - 20.52).abs() < 0.01));
        s.execute("form.revolve", &json!({"axis_edge":axis})).unwrap();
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
            s.execute("form.revolve", &json!({"sketch":sketch,"axis_curve":"axis","around":around})).unwrap();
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
        // The axis: none, more than one, a point without a direction, no line, no straight line.
        assert!(refused(&mut s, arc.clone()).contains("select the axis to turn the profile about"));
        for mixed in [
            json!({"axis_curve":"axis","axis_direction":[0,0,1]}),
            json!({"axis_curve":"axis","axis_edge":0}),
            json!({"axis_body":"Support","axis_origin":[0,0,0]}),
        ] {
            assert!(refused(&mut s, with(mixed)).contains("name one axis: a sketch line, a CAD edge or a line through a point"));
        }
        assert!(refused(&mut s, with(json!({"axis_origin":[0,0,5]}))).contains("a stated axis needs a direction"));
        assert!(refused(&mut s, with(json!({"axis_direction":[0,0,0]}))).contains("a revolve axis needs a finite point and a direction"));
        assert!(refused(&mut s, with(json!({"axis_sketch":sketch}))).contains("name the line of the axis sketch: axis_curve"));
        assert!(refused(&mut s, with(json!({"axis_edge":0}))).contains("name the body of the axis edge: axis_body"));
        assert!(
            refused(&mut s, with(json!({"axis_curve":"axis","axis_sketch":999})))
                .contains("the revolve axis sketch is missing or follows the edited Form")
        );
        assert!(
            refused(&mut s, with(json!({"axis_body":"Nothing","axis_edge":0})))
                .contains("the revolve axis body is missing or follows the edited Form")
        );
        assert!(refused(&mut s, with(json!({"axis_curve":"gone"}))).contains("the revolve axis: pipe source curve `gone` is missing"));
        assert!(refused(&mut s, with(json!({"axis_curve":"arc"}))).contains("the revolve axis must be a straight line or edge"));
        // The profile: none, across the axis, two runs beside it, on the axis.
        assert!(refused(&mut s, json!({"axis_curve":"axis"})).contains("select a sketch or CAD edge profile for the revolve"));
        assert!(refused(&mut s, json!({"sketch":sketch,"curves":["across"],"axis_curve":"axis"})).contains("one half-plane beside the axis"));
        let two = refused(&mut s, json!({"sketch":sketch,"curves":["arc","far"],"axis_curve":"axis"}));
        assert!(two.contains("a Form Revolve profile is one chain of curves") && two.contains("2 separate runs"), "{two}");
        assert!(refused(&mut s, json!({"sketch":sketch,"curves":["axis"],"axis_curve":"axis"})).contains("the profile lies on the axis"));
        // The settings.
        for wrong in
            [json!({"angle":0}), json!({"angle":400}), json!({"segments":0}), json!({"around":2}), json!({"around":257}), json!({"corner_angle":0})]
        {
            let mut request = with(json!({"axis_curve":"axis"}));
            request.as_object_mut().unwrap().extend(wrong.as_object().unwrap().clone());
            assert!(refused(&mut s, request).contains("0.001 to 360 degrees either way"));
        }
        // Two segments between two ends on the axis; closed ends on a part of a turn of the half disc.
        assert!(refused(&mut s, with(json!({"axis_curve":"axis","segments":2}))).contains("needs at least 3 segments"));
        let half_disc = json!({"sketch":sketch,"curves":["arc","axis"],"axis_curve":"axis","angle":180});
        assert!(refused(&mut s, half_disc).contains("closed ends need a profile that stays off the axis"));
        // The arc with the line on the axis is the half disc, and the arc alone makes the same Form.
        s.execute("form.revolve", &json!({"sketch":sketch,"curves":["arc","axis"],"axis_curve":"axis"})).unwrap();
        let whole = open_form(&s).cage;
        s.execute("form.prototype.close", &json!({})).unwrap();
        s.execute("form.revolve", &with(json!({"axis_curve":"axis"}))).unwrap();
        assert_eq!(open_form(&s).cage, whole);
    }
}
