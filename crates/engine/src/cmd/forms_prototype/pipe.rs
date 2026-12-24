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
    /// The source state and the open Form's source, as [`pick_source`] reads a source.
    pub fn source(&self) -> (&crate::doc::ModelState, Option<&PipeSource>) {
        (&self.state, self.old_source.as_ref())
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
/// The sketch curves or body edges a request names in `state`, or `old_source`, what the open
/// Form has in their place, when it names none. Curves or edges without their sketch or body
/// are those of the old source's.
pub(super) fn pick_source(
    (state, old_source): (&crate::doc::ModelState, Option<&PipeSource>),
    wording: &Wording,
    sketch: Option<u64>,
    curves: Option<Vec<String>>,
    body: Option<String>,
    edges: Option<Vec<usize>>,
) -> Result<PipeSource> {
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
        old_source.cloned().ok_or_else(|| error(format!("select a sketch or CAD edge {} for the {}", wording.source, wording.purpose)))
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
        Some(Generator::Loft(_)) => "changing a sculpted loft requires explicit regeneration from its sections",
        Some(Generator::Sweep(_)) => "changing a sculpted sweep requires explicit regeneration from its profile and path",
        None => "changing a sculpted pipe requires explicit regeneration from its path",
    })
}
pub(super) fn create(s: &mut Session, p: &Value) -> Result<Value> {
    let args: params::Pipe = parse(p)?;
    let authoring = authoring(s, &WORDING)?;
    let current = s.forms_prototype.as_ref();
    let existing = current.and_then(|f| f.pipe.as_deref());
    let source = pick_source(authoring.source(), &WORDING, args.sketch, args.curves, args.body, args.edges)?;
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
