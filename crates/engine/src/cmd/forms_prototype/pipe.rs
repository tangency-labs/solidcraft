//! Pipe source evaluation uses the Form author's frame; stored edit picks are world-space.
use super::*;
use crate::doc::forms::{Definition, Generator, Pipe, PipeSource, Placement, SourceModel};
use crate::forms_prototype::validation::{authoring_frame, pipe_source_state};
use solidcraft_feature_forms::{
    pipe_network::{PipeSettings, SegmentOverride},
    primitives::Parameters,
};
use std::collections::BTreeMap;

fn error(message: impl ToString) -> EngineError {
    EngineError::Other(message.to_string())
}

/// Where the Form author's `component` stands in the world.
fn frame(s: &Session, component: u64) -> crate::doc::Mat {
    let path = s.forms_prototype.as_ref().filter(|form| form.authoring_component == component).map_or_else(
        || (component == s.active_component).then_some(s.active_occurrence_path.as_deref()).flatten(),
        |form| form.authoring_path.as_deref(),
    );
    authoring_frame(&s.doc, &s.pending_moves, component, path)
}
/// Adds the feature of a new Form, which has its picks in the world: `add_feature` takes all a
/// feature has in coordinates from there into the active component. The line a revolve states
/// as its axis is in the Form author's `component` already, as a Revolve's is in its own, and
/// stays as it is when that is the active component. Into another one it goes by way of the
/// world.
pub(super) fn add_feature(s: &mut Session, p: &Value, mut kind: crate::doc::FeatureKind, component: u64) -> Result<Value> {
    fn stated(kind: &mut crate::doc::FeatureKind) -> Option<&mut crate::doc::AxisRef> {
        let crate::doc::FeatureKind::Form { definition, .. } = kind else { return None };
        definition.pipe.as_deref_mut().and_then(Pipe::axis_mut).filter(|axis| matches!(axis, crate::doc::AxisRef::Line { .. }))
    }
    let Some(own) = stated(&mut kind).cloned() else {
        return crate::cmd::features::add_feature(s, p, kind);
    };
    if component != s.active_component {
        let frame = frame(s, component);
        if let Some(axis) = stated(&mut kind) {
            axis.transform_geometry(&frame);
        }
        return crate::cmd::features::add_feature(s, p, kind);
    }
    crate::cmd::component::to_active_frame(s, &mut kind);
    if let Some(axis) = stated(&mut kind) {
        *axis = own;
    }
    crate::cmd::features::add_feature_local(s, p, kind)
}
/// The model the Form reads its source in, in the frame of its author `component`; that frame;
/// and the same model before it was moved into the frame, where an edge of one placement is
/// found (`SourceModel::unframed`).
pub(super) fn state(
    s: &Session,
    component: u64,
    editing: Option<u64>,
) -> Result<(crate::doc::ModelState, crate::doc::Mat, std::sync::Arc<crate::doc::ModelState>)> {
    let frame = frame(s, component);
    crate::kernel::affine::inverse(&frame).map_err(|_| error("the pipe author frame is not invertible"))?;
    let before = editing.map_or_else(|| s.model.state(), |id| s.model.state_before(id));
    let state = pipe_source_state(&s.doc, &before, component, frame)?.into_owned();
    Ok((state, frame, before))
}
pub(super) fn recompute(s: &Session, definition: &mut Definition, component: u64, editing: Option<u64>) -> Result<()> {
    let Some(pipe) = &definition.pipe else {
        return Ok(());
    };
    let (state, frame, unframed) = state(s, component, editing)?;
    let inverse = crate::kernel::affine::inverse(&frame).map_err(|_| error("the pipe author frame is not invertible"))?;
    let mut local = pipe.as_ref().clone();
    local.transform_picks(&inverse);
    let model = SourceModel::new(&s.doc, component, &state, &unframed);
    definition.cage = local.recompute(&definition.cage, &model)?;
    Ok(())
}
/// The words of a command that makes a Form from sketch curves or CAD edges.
pub(super) struct Wording {
    /// The command's label: "Form Pipe".
    pub tool: &'static str,
    /// What it makes, with its article: "a pipe".
    pub made: &'static str,
    /// The source's role in a message about it: "pipe".
    pub noun: &'static str,
    /// What the source curves are: "path".
    pub source: &'static str,
    /// What the source is for: "pipe".
    pub purpose: &'static str,
}
const WORDING: Wording = Wording { tool: "Form Pipe", made: "a pipe", noun: "pipe", source: "path", purpose: "pipe" };
/// The component the Form is authored in, the source state in its frame, that frame, and the
/// open Form's source in it.
pub(super) struct Authoring {
    pub component: u64,
    pub state: crate::doc::ModelState,
    pub frame: crate::doc::Mat,
    pub old_source: Option<PipeSource>,
    /// `state` before it was moved into the frame.
    pub unframed: std::sync::Arc<crate::doc::ModelState>,
}
impl Authoring {
    /// The model the Form reads its source in.
    pub fn model<'a>(&'a self, s: &'a Session) -> SourceModel<'a> {
        SourceModel::new(&s.doc, self.component, &self.state, &self.unframed)
    }
}
pub(super) fn authoring(s: &Session, wording: &Wording) -> Result<Authoring> {
    super::keeps_net(s)?;
    if s.active_sketch.is_some() {
        return Err(error(format!("finish the sketch before creating a {}", wording.tool)));
    }
    if s.forms_prototype.as_ref().is_some_and(|f| f.tool_original.is_some()) {
        return Err(error("apply or cancel the active Form tool first"));
    }
    refined_weld::check_replace(s)?;
    let current = s.forms_prototype.as_ref();
    if current.is_some_and(|f| !f.parts.is_empty() || f.consumed_features().next().is_some()) {
        return Err(error(format!("finish staged Forms before creating {}", wording.made)));
    }
    let component = current.map_or(s.active_component, |f| f.authoring_component);
    let editing = current.and_then(|f| f.editing_feature);
    let (state, frame, unframed) = state(s, component, editing)?;
    let inverse = crate::kernel::affine::inverse(&frame).map_err(|_| error("the pipe author frame is not invertible"))?;
    let mut old_source = current.and_then(|f| f.pipe.as_deref()).map(|p| p.source.clone());
    if let Some(source) = &mut old_source {
        source.transform_picks(&inverse);
    }
    Ok(Authoring { component, state, frame, old_source, unframed })
}
/// The sketch curves or body edges a request names, or the open Form's source when it names none.
pub(super) fn pick_source(
    authoring: &Authoring,
    wording: &Wording,
    sketch: Option<u64>,
    curves: Option<Vec<String>>,
    body: Option<String>,
    edges: Option<Vec<usize>>,
) -> Result<PipeSource> {
    let Authoring { state, old_source, .. } = authoring;
    if sketch.is_some() && body.is_some()
        || sketch.is_some() && edges.is_some()
        || body.is_some() && curves.is_some()
        || curves.is_some() && edges.is_some()
    {
        return Err(error(format!("select one sketch {} or one body's edges", wording.source)));
    }
    let sketch = sketch.or_else(|| {
        if curves.is_some() {
            match old_source {
                Some(PipeSource::Sketch { sketch, .. }) => Some(sketch.0),
                _ => None,
            }
        } else {
            None
        }
    });
    let body = body.or_else(|| {
        if edges.is_some() {
            match old_source {
                Some(PipeSource::Edges { body, .. }) => Some(body.0.clone()),
                _ => None,
            }
        } else {
            None
        }
    });
    if let Some(id) = sketch {
        let solved = state
            .sketches
            .iter()
            .find(|s| s.feature == id)
            .ok_or_else(|| error(format!("the {} source sketch is missing or follows the edited Form", wording.noun)))?;
        Ok(PipeSource::from_sketch(solved, curves.as_deref().unwrap_or_default())?)
    } else if let Some(name) = body {
        let body = state.body(&name).ok_or_else(|| error(format!("the {} source body is missing or follows the edited Form", wording.noun)))?;
        let edges = edges.unwrap_or_else(|| (0..body.body.edge_count()).take(129).collect());
        Ok(PipeSource::from_edges(body, &edges)?)
    } else if curves.is_some() || edges.is_some() {
        Err(error(format!("select a {} source before its curves or edges", wording.noun)))
    } else {
        old_source.clone().ok_or_else(|| error(format!("select a sketch or CAD edge {} for the {}", wording.source, wording.purpose)))
    }
}
/// Opens the generated cage as the editable Form. A Form that already follows a source keeps
/// its placement and what Finish makes; any other starts with no choice of that. `size` is the
/// nominal dimension its primitive parameters record.
pub(super) fn install(
    s: &mut Session,
    frame: &crate::doc::Mat,
    mut pipe: Pipe,
    built: solidcraft_feature_forms::pipe_network::BuiltPipe,
    size: f64,
) -> Result<Value> {
    pipe.transform_picks(frame);
    let following = s.forms_prototype.as_ref().filter(|f| f.pipe.is_some());
    let (placement, result) = match following {
        Some(form) => (form.placement.clone(), form.result),
        None => (Placement::from_matrix(frame)?, None),
    };
    let definition = Definition {
        imported: None,
        pipe: Some(Box::new(pipe)),
        profile: None,
        matching: None,
        placement,
        cage: built.cage,
        parameters: Parameters { kind: "pipe".into(), dimensions: [size; 3], ..Default::default() },
        hierarchy: None,
        symmetry: None,
        frozen: Default::default(),
        result,
    };
    if let Some(current) = &mut s.forms_prototype {
        current.adopt_pipe(definition)?;
        current.pipe_segments = built.segments;
    } else {
        let mut form = crate::forms_prototype::Form::from_definition(definition, 2, None)?;
        form.authoring_component = s.active_component;
        form.pipe_segments = built.segments;
        form.authoring_path = s.active_occurrence_path.clone();
        s.forms_prototype = Some(Box::new(form));
    }
    Ok(s.forms_prototype.as_ref().map_or_else(|| json!({"active":false}), |f| f.inspect()))
}
/// The refusal to replace a sculpted cage that was not asked for, in the words of what the Form is.
pub(super) fn sculpted(pipe: &Pipe) -> EngineError {
    error(match pipe.generator {
        Some(Generator::Extrude(_)) => "changing a sculpted extrusion requires explicit regeneration from its profile",
        Some(Generator::Revolve(_)) => "changing a sculpted revolve requires explicit regeneration from its profile",
        None => "changing a sculpted pipe requires explicit regeneration from its path",
    })
}
pub(super) fn create(s: &mut Session, p: &Value) -> Result<Value> {
    let args: params::Pipe = parse(p)?;
    let authoring = authoring(s, &WORDING)?;
    let current = s.forms_prototype.as_ref();
    let existing = current.and_then(|f| f.pipe.as_deref());
    let source = pick_source(&authoring, &WORDING, args.sketch, args.curves, args.body, args.edges)?;
    let mut settings = existing.map_or_else(PipeSettings::default, |p| p.settings.clone());
    if let Some(d) = args.diameter {
        settings.diameter = d;
    }
    if let Some(n) = args.section_density {
        settings.section_density = n;
    }
    if let Some(n) = args.path_samples {
        settings.path_samples = n;
    }
    if let Some(shape) = args.start {
        settings.start = shape.into();
    }
    if let Some(shape) = args.end {
        settings.end = shape.into();
    }
    if let Some(overrides) = args.overrides {
        if overrides.len() > 128 {
            return Err(error("select at most 128 pipe segment overrides"));
        }
        let mut next = BTreeMap::new();
        for value in overrides {
            if next
                .insert(value.segment, SegmentOverride { diameter: value.diameter.filter(|d| *d != 0.0), samples: value.samples.filter(|n| *n != 0) })
                .is_some()
            {
                return Err(error("pipe segment override identities must be distinct"));
            }
        }
        next.retain(|_, v| v.diameter.is_some() || v.samples.is_some());
        settings.overrides = next;
    }
    settings.validate().map_err(error)?;
    if let Some(existing) = existing
        && !existing.follow_path
        && !args.regenerate
    {
        if existing.generator.is_none() && authoring.old_source.as_ref() == Some(&source) && existing.settings == settings {
            return Ok(current.map_or_else(|| json!({"active":false}), |f| f.inspect()));
        }
        return Err(sculpted(existing));
    }
    let pipe = Pipe { source, settings, follow_path: true, generator: None };
    let built = pipe.rebuild(&authoring.model(s))?;
    let diameter = pipe.settings.diameter;
    install(s, &authoring.frame, pipe, built, diameter)
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_feature_forms::pipe_network::EndShape;
    use solidcraft_kernel::api::Vec3;

    /// A line from the origin along +X in the sketch "Rod", its length driven by the parameter
    /// `length`, 40 mm.
    fn rod(s: &mut Session) -> u64 {
        s.execute("parameters.change", &json!({"name":"length","expression":"40 mm"})).unwrap();
        let sketch = s.execute("sketch.create", &json!({"plane":"XY","name":"Rod"})).unwrap()["sketch"].as_u64().unwrap();
        let line = s.execute("sketch.line", &json!({"points":[[0,0],[38,0]]})).unwrap()["created"]["curves"][0].as_str().unwrap().to_owned();
        let active = s.doc.sketch(s.active_sketch.unwrap()).unwrap();
        let solidcraft_sketch::CurveKind::Line { a, .. } = active.curves[0].kind else { panic!("line") };
        let start = active.points[a].id.clone();
        s.execute("sketch.constraint.coincident", &json!({"a":start,"b":"origin"})).unwrap();
        s.execute("sketch.constraint.horizontal_vertical", &json!({"line":line,"mode":"horizontal"})).unwrap();
        s.execute("sketch.dimension", &json!({"entities":[line],"value":"length"})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        sketch
    }
    fn open_form(s: &Session) -> Definition {
        s.forms_prototype.as_ref().unwrap().definition()
    }
    fn ends(s: &Session) -> [EndShape; 2] {
        let settings = &s.forms_prototype.as_ref().unwrap().pipe.as_ref().unwrap().settings;
        [settings.start, settings.end]
    }
    fn measured(s: &mut Session) -> Value {
        s.execute("inspect.measure", &json!({})).unwrap()
    }
    /// The body's extent along X.
    fn along_x(m: &Value) -> [f64; 2] {
        let bbox = &m["bodies"][0]["bbox"];
        [bbox["min"][0].as_f64().unwrap(), bbox["max"][0].as_f64().unwrap()]
    }

    // The cage of a pipe of diameter 10 along the 40 mm line has 8 points around (one section
    // segment) on 4 rings, three path samples. Catmull-Clark takes the 8-point ring of radius 5 to
    // the cubic B-spline of its points: at a ring point (p₋ + 4 p + p₊) / 6, 5 (4 + 2 cos 45°) / 6 =
    // 4.51184 mm from the axis, and half way between two, along their bisector,
    // 5 (46 cos 22.5° + 2 cos 67.5°) / 48 = 4.50665 mm. Behind sharp rims, which stay in their end
    // planes, the straight pipe is that section drawn from x = 0 to x = 40: its volume lies between
    // π 4.50665² 40 = 2552.2 mm³ and π 4.51184² 40 = 2558.1 mm³ (0.8133 of π r² L), and its side
    // between 2π 4.50665 40 = 1132.6 mm² and 2π 4.51184 40 = 1133.9 mm². The CAD fit within
    // 0.01 mm moves a volume by at most 0.01 mm times the area, 1134 + 2 π 4.512² < 1262 mm².
    const VOLUME: [f64; 2] = [2552.2 - 12.62, 2558.1 + 12.62];

    #[test]
    fn form_pipe_flat_ends_finish_to_the_section_drawn_along_the_path_and_a_point_to_its_tip() {
        let mut s = Session::default();
        let sketch = rod(&mut s);
        let reply = s.execute("form.pipe", &json!({"sketch":sketch,"diameter":10,"start":"flat","end":"flat"})).unwrap();
        assert_eq!((reply["pipe"]["settings"]["start"].as_str(), reply["pipe"]["settings"]["end"].as_str()), (Some("flat"), Some("flat")));
        // 4 rings of 8 points and 3 layers of 8 faces, and at each end a 2 by 2 grid around a new
        // middle point; the two end rings are sharp.
        let cage = open_form(&s).cage;
        assert_eq!((cage.points.len(), cage.faces.len()), (34, 32));
        assert_eq!((cage.edge_creases.len(), cage.vertex_creases.len()), (16, 0));
        let feature = s.execute("form.prototype.commit", &json!({"name":"Rod form","tolerance":0.01})).unwrap()["feature"].as_u64().unwrap();
        assert!(s.model.result(feature).unwrap().error.is_none());
        let m = measured(&mut s);
        assert_eq!(m["bodies"][0]["closed"], true, "{m}");
        let volume = m["total"]["volume_mm3"].as_f64().unwrap();
        assert!(VOLUME[0] < volume && volume < VOLUME[1], "{volume}");
        let [low, high] = along_x(&m);
        assert!(low.abs() < 0.02 && (high - 40.0).abs() < 0.02, "{low} {high}");

        // Edit Form: the end becomes a point, one undo step, its tip one radius past the end.
        s.execute("form.edit", &json!({"feature":feature})).unwrap();
        let flat = open_form(&s);
        s.execute("form.pipe", &json!({"end":"point"})).unwrap();
        assert_eq!(ends(&s), [EndShape::Flat, EndShape::Point]);
        let pointed = open_form(&s);
        assert_eq!((pointed.cage.points.len(), pointed.cage.edge_creases.len(), pointed.cage.vertex_creases.len()), (34, 8, 1));
        let tip = pointed.cage.vertex_creases[0].vertex;
        assert!(pointed.cage.points[tip].dist(Vec3::new(45.0, 0.0, 0.0)) < 1e-9, "{:?}", pointed.cage.points[tip]);
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(open_form(&s), flat);
        s.execute("form.prototype.redo", &json!({})).unwrap();
        assert_eq!(open_form(&s), pointed);
        assert!(s.forms_prototype.as_ref().unwrap().pipe.as_ref().unwrap().follow_path);
        // Finish at the default tolerance. The tip's limit lies between 16 r / 36 and r past the
        // end (see below): x in (42.22, 45].
        s.execute("form.prototype.commit", &json!({})).unwrap();
        assert!(s.model.result(feature).unwrap().error.is_none());
        let m = measured(&mut s);
        assert_eq!(m["bodies"][0]["closed"], true, "{m}");
        let [low, high] = along_x(&m);
        assert!(low.abs() < 0.06 && 40.0 + 16.0 * 5.0 / 36.0 < high && high < 45.06, "{low} {high}");

        // The Form follows its sketch: a 50 mm line moves the tip by 10 mm.
        s.execute("parameters.change", &json!({"name":"length","expression":"50 mm"})).unwrap();
        assert!(s.model.result(feature).unwrap().error.is_none());
        let [low, moved] = along_x(&measured(&mut s));
        assert!(low.abs() < 0.06 && (moved - high - 10.0).abs() < 0.1, "{low} {high} {moved}");

        // The design saves both shapes in the pipe settings and reads them back.
        let saved = serde_json::to_value(s.doc.as_ref()).unwrap();
        let record = saved["features"].as_array().unwrap().iter().find(|f| f["id"] == feature).unwrap();
        let settings = &record["definition"]["pipe"]["settings"];
        assert_eq!((settings["start"].as_str(), settings["end"].as_str()), (Some("flat"), Some("point")), "{settings}");
        let restored: crate::doc::Document = serde_json::from_value(saved).unwrap();
        assert_eq!(restored.feature(feature).unwrap(), s.doc.feature(feature).unwrap());
        let mut reopened = Session { doc: std::sync::Arc::new(restored), ..Default::default() };
        reopened.refresh();
        assert!(reopened.model.result(feature).unwrap().error.is_none());
        reopened.execute("form.edit", &json!({"feature":feature})).unwrap();
        assert_eq!(ends(&reopened), [EndShape::Flat, EndShape::Point]);
    }

    // At one section segment a closed end's grid has one inner point, its middle; its four edge
    // and four face neighbours are points of the end ring. Catmull-Clark takes a smooth point of
    // four edges to (16 v + 4 Σ edge neighbours + Σ face neighbours) / 36, so a pointed end's tip,
    // drawn one radius r past the end, has its limit between 16 r / 36 past the end (smooth) and
    // r (sharp) whatever its sharpness.
    #[test]
    fn form_pipe_pointed_ends_finish_at_the_default_tolerance_at_diameters_20_and_40() {
        for diameter in [20.0, 40.0] {
            let radius = diameter / 2.0;
            let mut s = Session::default();
            let sketch = rod(&mut s);
            s.execute("form.pipe", &json!({"sketch":sketch,"diameter":diameter,"start":"flat","end":"point"})).unwrap();
            let reply = s.execute("form.prototype.commit", &json!({"name":"Rod form"})).unwrap_or_else(|e| panic!("d {diameter}: {e}"));
            let feature = reply["feature"].as_u64().unwrap();
            assert!(s.model.result(feature).unwrap().error.is_none());
            let m = measured(&mut s);
            assert_eq!(m["bodies"][0]["closed"], true, "{m}");
            let [low, high] = along_x(&m);
            assert!(low.abs() < 0.06, "d {diameter}: {low}");
            assert!(40.0 + 16.0 * radius / 36.0 < high && high < 40.0 + radius + 0.06, "d {diameter}: {high}");
        }
        // Five lines of 20.6 mm, three path samples each: 16 rings of 8 points, 120 side faces and
        // a pointed grid of 4 faces at each end, 128 in all.
        let mut s = Session::default();
        let sketch = s.execute("sketch.create", &json!({"plane":"XY","name":"Zigzag"})).unwrap()["sketch"].as_u64().unwrap();
        s.execute("sketch.line", &json!({"points":[[0,0],[20,5],[40,0],[60,5],[80,0],[100,5]]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("form.pipe", &json!({"sketch":sketch,"diameter":10,"start":"point","end":"point"})).unwrap();
        let cage = open_form(&s).cage;
        assert_eq!((cage.faces.len(), cage.vertex_creases.len()), (128, 2));
        let feature = s.execute("form.prototype.commit", &json!({"name":"Zigzag form"})).unwrap()["feature"].as_u64().unwrap();
        assert!(s.model.result(feature).unwrap().error.is_none());
        assert_eq!(measured(&mut s)["bodies"][0]["closed"], true);
    }

    #[test]
    fn form_pipe_open_ends_finish_to_a_surface_and_soft_ends_save_as_before() {
        let mut s = Session::default();
        let sketch = rod(&mut s);
        // No shape given: soft ends, the flat grids without creases every pipe had, saved as before.
        let reply = s.execute("form.pipe", &json!({"sketch":sketch,"diameter":10})).unwrap();
        let settings = &reply["pipe"]["settings"];
        assert!(settings.get("start").is_none() && settings.get("end").is_none(), "{settings}");
        let soft = open_form(&s);
        assert_eq!((soft.cage.points.len(), soft.cage.faces.len()), (34, 32));
        assert!(soft.cage.edge_creases.is_empty() && soft.cage.vertex_creases.is_empty());
        assert!(soft.cage.points[32].dist(Vec3::ZERO) < 1e-9 && soft.cage.points[33].dist(Vec3::new(40.0, 0.0, 0.0)) < 1e-9);
        // Naming the default changes nothing; an unknown shape is refused by name and changes nothing.
        s.execute("form.pipe", &json!({"start":"soft","end":"soft"})).unwrap();
        assert_eq!(open_form(&s), soft);
        let error = s.execute("form.pipe", &json!({"start":"spike"})).unwrap_err().to_string();
        assert!(error.contains("invalid parameters for `form.pipe`: `start`"), "{error}");
        assert_eq!(open_form(&s), soft);
        let feature = s.execute("form.prototype.commit", &json!({"name":"Soft rod","tolerance":0.01})).unwrap()["feature"].as_u64().unwrap();
        let saved = serde_json::to_value(s.doc.as_ref()).unwrap();
        let record = saved["features"].as_array().unwrap().iter().find(|f| f["id"] == feature).unwrap();
        let settings = &record["definition"]["pipe"]["settings"];
        assert_eq!(settings, &json!({"diameter":10.0,"section_density":1,"path_samples":3,"overrides":{}}), "the settings an older design has");
        // That record read back rebuilds the same cage.
        let mut reopened = Session { doc: std::sync::Arc::new(serde_json::from_value(saved).unwrap()), ..Default::default() };
        reopened.refresh();
        reopened.execute("form.edit", &json!({"feature":feature})).unwrap();
        assert_eq!(ends(&reopened), [EndShape::Soft; 2]);
        assert_eq!(open_form(&reopened).cage, soft.cage);

        // Both ends open: the 4 rings and their 24 faces, two openings, and a sheet: the side of
        // the section drawn 40 mm, 1132.6 to 1133.9 mm². A surface 0.01 mm off a tube of radius
        // 4.5 differs in area by 0.01 / 4.5 of it, 2.6 mm² at most.
        let mut s = Session::default();
        let sketch = rod(&mut s);
        s.execute("form.pipe", &json!({"sketch":sketch,"diameter":10,"start":"open","end":"open"})).unwrap();
        let cage = open_form(&s).cage;
        assert_eq!((cage.points.len(), cage.faces.len(), cage.boundary_loops().unwrap().len()), (32, 24, 2));
        s.execute("form.prototype.commit", &json!({"tolerance":0.01})).unwrap();
        let m = measured(&mut s);
        assert_eq!(m["bodies"][0]["closed"], false, "{m}");
        let area = m["bodies"][0]["area_mm2"].as_f64().unwrap();
        assert!((1132.6 - 2.6..1133.9 + 2.6).contains(&area), "{area}");
    }

    /// A pipe along a quarter arc about (`l`, 0): from the origin, where the arc runs along +Y,
    /// to (`l`, `l`), where it runs along +X. The pipe starts at (`l`, `l`).
    fn arc_pipe(l: f64, diameter: f64, density: usize, samples: usize, [start, end]: [&str; 2]) -> Session {
        let mut s = Session::default();
        let sketch = s.execute("sketch.create", &json!({"plane":"XY","name":"Arc"})).unwrap()["sketch"].as_u64().unwrap();
        s.execute("sketch.arc.center_point", &json!({"center":[l,0],"start":[0,0],"end":[l,l],"clockwise":true})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute(
            "form.pipe",
            &json!({"sketch":sketch,"diameter":diameter,"section_density":density,"path_samples":samples,"start":start,"end":end}),
        )
        .unwrap();
        s
    }
    /// The points of the open Form's cage on the ring of `radius` about `centre`.
    fn ring(s: &Session, centre: Vec3, radius: f64) -> Vec<Vec3> {
        open_form(s).cage.points.into_iter().filter(|p| (p.dist(centre) - radius).abs() < 1e-6 * radius).collect()
    }
    /// How far `points` leave the plane through `centre` square to `normal`, at most.
    fn off_plane(points: &[Vec3], centre: Vec3, normal: Vec3) -> f64 {
        points.iter().map(|p| (*p - centre).dot(normal).abs()).fold(0.0, f64::max)
    }
    /// Finish the open Form at the default tolerance, or why that was refused.
    fn finished(s: &mut Session) -> std::result::Result<(), String> {
        let reply = s.execute("form.prototype.commit", &json!({"name":"Arc form"})).map_err(|e| e.to_string())?;
        s.model.result(reply["feature"].as_u64().unwrap()).unwrap().error.as_ref().map_or(Ok(()), |e| Err(e.to_string()))
    }

    // The two arcs of the review of the pipe ends, where Finish refused a flat start with a
    // failed kernel check: diameter 40 at two section segments and five path samples on a radius
    // of 600, and diameter 400 at one and two on 3200.
    //
    // The arc leaves the origin along +Y and reaches (l, l) along +X, so a flat end's ring lies
    // in y = 0 there and in x = l here, and the finished body ends on those planes. A soft end
    // stays square to the path's piece as sampled: a quarter arc in n pieces has its first chord
    // 45° / n off the arc's direction, so the ring of radius r reaches r sin(45° / n) past the
    // plane: 20 sin 9° = 3.1287 and 200 sin 22.5° = 76.537.
    #[test]
    fn form_pipe_flat_ends_on_quarter_arcs_sit_square_to_the_arc_and_finish() {
        for (l, diameter, density, samples, soft_reach) in [(600.0, 40.0, 2, 5, 3.1287), (3200.0, 400.0, 1, 2, 76.537)] {
            let (radius, far) = (diameter * 0.5, Vec3::new(l, l, 0.0));
            let mut s = arc_pipe(l, diameter, density, samples, ["flat", "flat"]);
            let (here, there) = (ring(&s, far, radius), ring(&s, Vec3::ZERO, radius));
            assert_eq!((here.len(), there.len()), (8 * density, 8 * density), "{l}");
            assert!(off_plane(&here, far, Vec3::X) < 1e-9 * l, "{l}: {here:?}");
            assert!(off_plane(&there, Vec3::ZERO, Vec3::Y) < 1e-9 * l, "{l}: {there:?}");
            finished(&mut s).unwrap_or_else(|e| panic!("{l}: {e}"));
            let bbox = measured(&mut s)["bodies"][0]["bbox"].clone();
            let (low_y, high_x) = (bbox["min"][1].as_f64().unwrap(), bbox["max"][0].as_f64().unwrap());
            assert!(low_y.abs() < 0.06 && (high_x - l).abs() < 0.06, "{l}: {bbox}");
            // As reported: the start flat, at (l, l), and the end soft.
            let mut s = arc_pipe(l, diameter, density, samples, ["flat", "soft"]);
            assert!(off_plane(&ring(&s, far, radius), far, Vec3::X) < 1e-9 * l, "{l}");
            let soft = off_plane(&ring(&s, Vec3::ZERO, radius), Vec3::ZERO, Vec3::Y);
            assert!((soft - soft_reach).abs() < 1e-3 * radius, "{l}: {soft}");
            finished(&mut s).unwrap_or_else(|e| panic!("{l}: {e}"));
        }
    }

    // A flat end sits square to its path's own direction there, whatever the path is drawn as,
    // and not to the first piece the path is sampled into.
    #[test]
    fn form_pipe_ends_take_their_direction_from_each_kind_of_path() {
        let flat = |s: &Session, radius: f64, ends: [(Vec3, Vec3); 2]| {
            for (centre, normal) in ends {
                let points = ring(s, centre, radius);
                assert_eq!(points.len(), 8, "{centre:?}");
                assert!(off_plane(&points, centre, normal) < 1e-7, "{centre:?}: {points:?}");
            }
        };
        // A control point spline of degree 3 on five points, two pieces: it leaves its first
        // point towards the second, along +Y, and reaches its last from the fourth, along +X.
        let mut s = Session::default();
        let sketch = s.execute("sketch.create", &json!({"plane":"XY","name":"Bend"})).unwrap()["sketch"].as_u64().unwrap();
        s.execute("sketch.spline.control_point", &json!({"points":[[0,0],[0,40],[20,80],[60,100],[100,100]],"degree":3})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("form.pipe", &json!({"sketch":sketch,"diameter":10,"start":"flat","end":"flat"})).unwrap();
        flat(&s, 5.0, [(Vec3::ZERO, Vec3::Y), (Vec3::new(100.0, 100.0, 0.0), Vec3::X)]);
        // A 3D arc: a quarter circle of radius 50 about (0, 10, 0) in the plane y = 10, from
        // (50, 10, 0), where it runs along +Z, through 50 / √2 on both axes to (0, 10, 50),
        // where it runs along -X.
        let mut s = Session::default();
        s.execute("sketch.create3d", &json!({"name":"Hoop"})).unwrap();
        s.execute("sketch.arc3d", &json!({"start":[50,10,0],"through":[35.35533905932738,10,35.35533905932738],"end":[0,10,50]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        let hoop = s.doc.find_feature("Hoop").unwrap().id;
        s.execute("form.pipe", &json!({"sketch":hoop,"diameter":10,"start":"flat","end":"flat"})).unwrap();
        flat(&s, 5.0, [(Vec3::new(50.0, 10.0, 0.0), Vec3::Z), (Vec3::new(0.0, 10.0, 50.0), Vec3::X)]);
        // A body's edge: the rounded bottom edge of a quarter disc of radius 50 about the origin,
        // from (50, 0, 0), where it runs along Y, to (0, 50, 0), where it runs along X.
        let mut s = Session::default();
        let sketch = s.execute("sketch.create", &json!({"plane":"XY","name":"Quarter"})).unwrap()["sketch"].as_u64().unwrap();
        s.execute("sketch.line", &json!({"points":[[0,50],[0,0],[50,0]]})).unwrap();
        s.execute("sketch.arc.center_point", &json!({"center":[0,0],"start":[50,0],"end":[0,50],"clockwise":false})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("solid.extrude", &json!({"sketch":sketch,"distance":5,"body_name":"Wedge"})).unwrap();
        let mesh = s.model.state().body("Wedge").unwrap().mesh();
        let rounded: Vec<_> =
            mesh.edges.iter().enumerate().filter(|(_, e)| e.len() > 2 && e.iter().all(|p| p.z.abs() < 1e-8)).map(|(i, _)| i).collect();
        assert_eq!(rounded.len(), 1);
        s.execute("form.pipe", &json!({"body":"Wedge","edges":rounded,"diameter":4,"start":"flat","end":"flat"})).unwrap();
        flat(&s, 2.0, [(Vec3::new(50.0, 0.0, 0.0), Vec3::Y), (Vec3::new(0.0, 50.0, 0.0), Vec3::X)]);
        // A body's spline edge: the bottom edge of the control point spline above, closed by a
        // line and extruded, with the spline's directions at its ends.
        let mut s = Session::default();
        let sketch = s.execute("sketch.create", &json!({"plane":"XY","name":"Lobe"})).unwrap()["sketch"].as_u64().unwrap();
        s.execute("sketch.spline.control_point", &json!({"points":[[0,0],[0,40],[20,80],[60,100],[100,100]],"degree":3})).unwrap();
        s.execute("sketch.line", &json!({"points":[[100,100],[0,0]]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("solid.extrude", &json!({"sketch":sketch,"distance":5,"body_name":"Lobe"})).unwrap();
        let mesh = s.model.state().body("Lobe").unwrap().mesh();
        let curved: Vec<_> =
            mesh.edges.iter().enumerate().filter(|(_, e)| e.len() > 2 && e.iter().all(|p| p.z.abs() < 1e-8)).map(|(i, _)| i).collect();
        assert_eq!(curved.len(), 1);
        s.execute("form.pipe", &json!({"body":"Lobe","edges":curved,"diameter":4,"start":"flat","end":"flat"})).unwrap();
        flat(&s, 2.0, [(Vec3::ZERO, Vec3::Y), (Vec3::new(100.0, 100.0, 0.0), Vec3::X)]);
    }

    // An arc of 120° of radius 4 about the sketch's origin, from (4, 0), where it runs along the
    // sketch's Y, to (-2, 3.464102), where it runs along (-0.866025, -0.5), sampled as one piece:
    // the chord lies 60° off the arc at both ends, on the limit up to which a flat end turns
    // square to the arc. There the limit's cosine read as a half or a rounding less, by the
    // plane the sketch lies in, and a flat end turned in one plane and not in another. It turns
    // in each: the ring of radius 2 about each flat end lies square to the arc there, and the
    // finished body has one area in all planes (a flat start alone 93.98 mm2, both flat 90.93).
    #[test]
    fn form_pipe_flat_ends_on_an_arc_of_120_degrees_in_one_piece_turn_in_every_plane() {
        let planes = [
            ([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            (
                [-7883.707245, 3717.445933, -8247.894022],
                [0.6682900640667584, 0.6493308282808826, -0.3629846631935171],
                [0.1666370957109258, 0.34487897660935435, 0.9237372839860434],
            ),
            ([1234.5, -678.9, 4321.0], [0.6, 0.8, 0.0], [0.0, 0.0, 1.0]),
            ([-9000.25, 7000.5, 3000.125], [0.0, 0.6, 0.8], [1.0, 0.0, 0.0]),
        ];
        for ends in [["flat", "soft"], ["flat", "flat"]] {
            let mut areas = Vec::new();
            for (origin, x, y) in planes {
                let plane = json!({"origin":origin,"x_dir":x,"y_dir":y});
                let [o, x, y] = [origin, x, y].map(|a| Vec3::new(a[0], a[1], a[2]));
                let mut s = Session::default();
                let sketch = s.execute("sketch.create", &json!({"plane":plane,"name":"Arc"})).unwrap()["sketch"].as_u64().unwrap();
                s.execute("sketch.arc.center_point", &json!({"center":[0,0],"start":[4,0],"end":[-2.0,3.4641016151377544],"clockwise":false}))
                    .unwrap();
                s.execute("sketch.finish", &json!({})).unwrap();
                s.execute("form.pipe", &json!({"sketch":sketch,"diameter":4,"section_density":3,"path_samples":1,"start":ends[0],"end":ends[1]}))
                    .unwrap();
                let flat = [(o + x * 4.0, y), (o + x * -2.0 + y * 3.4641016151377544, x * -0.8660254037844386 + y * -0.5)];
                for ((centre, normal), end) in flat.into_iter().zip(ends) {
                    if end == "flat" {
                        let points = ring(&s, centre, 2.0);
                        assert_eq!(points.len(), 24, "{o:?} {ends:?}");
                        assert!(off_plane(&points, centre, normal) < 1e-7, "{o:?} {ends:?}: {points:?}");
                    }
                }
                finished(&mut s).unwrap();
                let m = measured(&mut s);
                areas.push(m["bodies"][0]["area_mm2"].as_f64().unwrap());
            }
            assert!(areas.iter().all(|a| (a - areas[0]).abs() < 0.01), "{ends:?}: {areas:?}");
        }
    }

    // A control point spline on four points, its two middle ones dragged onto its start or onto
    // its end: the straight line from the origin to (100, 100, 0), along (1, 1, 0). The end they
    // lie on reads as the sketch's X, 45° off the line, and a flat end square to X was tilted by
    // that; both flat ends are square to the line. With all four on the origin the curve has no
    // length, and there is no pipe along it.
    #[test]
    fn form_pipe_ends_sit_square_to_a_spline_with_its_control_points_dragged_together() {
        let dragged = |moves: Value| {
            let mut s = Session::default();
            let sketch = s.execute("sketch.create", &json!({"plane":"XY","name":"Dragged"})).unwrap()["sketch"].as_u64().unwrap();
            s.execute("sketch.spline.control_point", &json!({"points":[[0,0],[0,40],[20,80],[100,100]],"degree":3})).unwrap();
            let reply = s.execute("sketch.move_points", &json!({"moves":moves})).unwrap();
            assert!(reply["moved"].as_array().unwrap().iter().all(|m| m["reached"] == true), "{reply}");
            s.execute("sketch.finish", &json!({})).unwrap();
            let made = s.execute("form.pipe", &json!({"sketch":sketch,"diameter":10,"start":"flat","end":"flat"})).map_err(|e| e.to_string());
            (s, made)
        };
        let along = Vec3::new(std::f64::consts::FRAC_1_SQRT_2, std::f64::consts::FRAC_1_SQRT_2, 0.0);
        for onto in [[0, 0], [100, 100]] {
            let (s, made) = dragged(json!([{"near":[0,40],"to":onto},{"near":[20,80],"to":onto}]));
            made.unwrap_or_else(|e| panic!("{onto:?}: {e}"));
            for centre in [Vec3::ZERO, Vec3::new(100.0, 100.0, 0.0)] {
                let points = ring(&s, centre, 5.0);
                assert_eq!(points.len(), 8, "{onto:?} {centre:?}");
                assert!(off_plane(&points, centre, along) < 1e-7, "{onto:?} {centre:?}: {points:?}");
            }
        }
        let (s, made) = dragged(json!([{"near":[0,40],"to":[0,0]},{"near":[20,80],"to":[0,0]},{"near":[100,100],"to":[0,0]}]));
        let refusal = made.unwrap_err();
        assert!(refusal.contains("positive length"), "{refusal}");
        assert!(s.forms_prototype.is_none());
    }

    // A 3D sketch curve kept as a traced intersection: where the plane z = 0 meets the cylinder
    // of radius 50 about Z, a quarter circle from (50, 0, 0), where it runs along +Y, to
    // (0, 50, 0), where it runs along -X, traced from a cubic Bézier leader. Its points are four
    // on the circle, 30° apart, so its last segments lie 15° off the circle's ends. No command
    // makes such a wire (two crossing cylinders give an exact spline), so the test puts the
    // record and the points on a drawn wire in place of its fit points. The curve's ends read
    // off the record as the circle's directions there, leaving it along -Y and -X. A Soft pipe
    // of diameter 4 along it builds; a Flat one sampled as one piece, a chord 45° off the
    // circle at both ends, has its end rings square to the circle, in y = 0 and x = 0.
    #[test]
    fn form_pipe_runs_along_a_traced_intersection_curve() {
        use solidcraft_kernel::api::record::brep::{Curve, Frame, Surface};
        use solidcraft_sketch::{WireCurve, WireEnd};
        let mut s = Session::default();
        s.execute("sketch.create3d", &json!({"name":"Traced"})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        let sketch = s.doc.find_feature("Traced").unwrap().id;
        let (start, end) = (Vec3::new(50.0, 0.0, 0.0), Vec3::new(0.0, 50.0, 0.0));
        let id = s.doc_mut().sketch_mut(sketch).unwrap().add_drawn_wire(&[start, end]).unwrap();
        let k = 27.614_237_491_539_672; // 50 · 4 (√2 - 1) / 3, a Bézier's quarter circle
        let traced = Curve::SurfaceIntersection {
            surfaces: [
                Box::new(Surface::Plane { origin: [0.0; 3], u_axis: [1.0, 0.0, 0.0], v_axis: [0.0, 1.0, 0.0] }),
                Box::new(Surface::Cylinder { frame: Frame { origin: [0.0; 3], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] }, radius: 50.0 }),
            ],
            leader: Box::new(Curve::Spline {
                knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
                points: vec![[50.0, 0.0, 0.0], [50.0, k, 0.0], [k, 50.0, 0.0], [0.0, 50.0, 0.0]],
            }),
            tolerance: 1e-6,
        };
        let (c, h) = (43.301_270_189_221_93, 25.0); // 50 cos 30°, 50 sin 30°
        let wires = &mut s.doc_mut().sketch_mut(sketch).unwrap().wires;
        let wire = wires.iter_mut().find(|w| w.id == id).unwrap();
        wire.fit.clear();
        wire.pts = vec![start, Vec3::new(c, h, 0.0), Vec3::new(h, c, 0.0), end];
        wire.exact = vec![WireCurve { curve: traced, interval: [0.0, 1.0] }];
        s.refresh();
        let wire = &s.doc.sketch(sketch).unwrap().wires[0];
        assert!(matches!(wire.exact[0].curve, Curve::SurfaceIntersection { .. }));
        for (end, leaving) in [(WireEnd::Start, Vec3::new(0.0, -1.0, 0.0)), (WireEnd::End, Vec3::new(-1.0, 0.0, 0.0))] {
            let (_, direction) = wire.end_leaving(end).unwrap();
            assert!(direction.dist(leaving) < 1e-9, "{end:?}: {direction:?}");
        }
        s.execute("form.pipe", &json!({"sketch":sketch,"curves":[id],"diameter":4,"start":"soft","end":"soft"})).unwrap();
        assert!(!open_form(&s).cage.points.is_empty());
        s.execute("form.pipe", &json!({"sketch":sketch,"curves":[id],"path_samples":1,"start":"flat","end":"flat"})).unwrap();
        for (centre, normal) in [(start, Vec3::Y), (end, Vec3::X)] {
            let points = ring(&s, centre, 2.0);
            assert_eq!(points.len(), 8, "{centre:?}");
            assert!(off_plane(&points, centre, normal) < 1e-7, "{centre:?}: {points:?}");
        }
    }

    /// An end changed on a pipe keeps what Finish makes: with Result set to Solid, an end made
    /// Open leaves an opening that Finish refuses, as it would any solid Form's, instead of
    /// turning the pipe into a surface. Setting Result to Surface finishes it as one.
    #[test]
    fn form_pipe_end_changes_keep_the_chosen_result() {
        use crate::doc::forms::FormResult;
        let mut s = Session::default();
        let sketch = rod(&mut s);
        s.execute("form.pipe", &json!({"sketch":sketch,"diameter":10,"start":"flat","end":"flat"})).unwrap();
        s.execute("form.prototype.finish_options", &json!({"result":"solid"})).unwrap();
        let reply = s.execute("form.pipe", &json!({"end":"point"})).unwrap();
        assert_eq!(reply["result"], "solid", "a closed end keeps the choice");
        let reply = s.execute("form.pipe", &json!({"end":"open"})).unwrap();
        assert_eq!(reply["result"], "solid", "an open end keeps it too");
        assert_eq!(s.forms_prototype.as_ref().unwrap().result, Some(FormResult::Solid));
        let error = s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap_err().to_string();
        assert!(error.contains("closed cage") && error.contains("Surface"), "{error}");
        assert!(s.forms_prototype.is_some(), "the Form stays open to be fixed");
        s.execute("form.prototype.finish_options", &json!({"result":"surface"})).unwrap();
        let feature = s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap()["feature"].as_u64().unwrap();
        assert_eq!(measured(&mut s)["bodies"][0]["closed"], false);
        let crate::doc::FeatureKind::Form { definition, .. } = &s.doc.feature(feature).unwrap().kind else { panic!("a Form") };
        assert_eq!(definition.result, Some(FormResult::Surface));
    }
}
