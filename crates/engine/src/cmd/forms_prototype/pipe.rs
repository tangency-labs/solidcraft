//! Pipe source evaluation uses the Form author's frame; stored edit picks are world-space.
use super::*;
use crate::doc::forms::{Definition, Generator, Pipe, PipeSource, Placement};
use crate::forms_prototype::validation::{authoring_frame, pipe_source_state};
use solidcraft_feature_forms::{
    pipe_network::{PipeSettings, SegmentOverride},
    primitives::Parameters,
};
use std::collections::BTreeMap;

fn error(message: impl ToString) -> EngineError {
    EngineError::Other(message.to_string())
}

pub(super) fn state(s: &Session, component: u64, editing: Option<u64>) -> Result<(crate::doc::ModelState, crate::doc::Mat)> {
    let path = s.forms_prototype.as_ref().filter(|form| form.authoring_component == component).map_or_else(
        || (component == s.active_component).then_some(s.active_occurrence_path.as_deref()).flatten(),
        |form| form.authoring_path.as_deref(),
    );
    let frame = authoring_frame(&s.doc, &s.pending_moves, component, path);
    crate::kernel::affine::inverse(&frame).map_err(|_| error("the pipe author frame is not invertible"))?;
    let before = editing.map_or_else(|| s.model.state(), |id| s.model.state_before(id));
    let state = pipe_source_state(&s.doc, &before, component, frame)?.into_owned();
    Ok((state, frame))
}
pub(super) fn recompute(s: &Session, definition: &mut Definition, component: u64, editing: Option<u64>) -> Result<()> {
    let Some(pipe) = &definition.pipe else {
        return Ok(());
    };
    let (state, frame) = state(s, component, editing)?;
    let inverse = crate::kernel::affine::inverse(&frame).map_err(|_| error("the pipe author frame is not invertible"))?;
    let mut local = pipe.as_ref().clone();
    local.source.transform_picks(&inverse);
    definition.cage = local.recompute(&definition.cage, &state)?;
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
/// The source state in the author's frame, that frame, and the open Form's source in it.
pub(super) struct Authoring {
    pub state: crate::doc::ModelState,
    pub frame: crate::doc::Mat,
    pub old_source: Option<PipeSource>,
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
    let (state, frame) = state(s, component, editing)?;
    let inverse = crate::kernel::affine::inverse(&frame).map_err(|_| error("the pipe author frame is not invertible"))?;
    let mut old_source = current.and_then(|f| f.pipe.as_deref()).map(|p| p.source.clone());
    if let Some(source) = &mut old_source {
        source.transform_picks(&inverse);
    }
    Ok(Authoring { state, frame, old_source })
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
/// its placement. `size` is the nominal dimension its primitive parameters record.
pub(super) fn install(
    s: &mut Session,
    frame: &crate::doc::Mat,
    mut pipe: Pipe,
    built: solidcraft_feature_forms::pipe_network::BuiltPipe,
    size: f64,
) -> Result<Value> {
    pipe.source.transform_picks(frame);
    let current = s.forms_prototype.as_ref();
    let placement = if current.is_some_and(|f| f.pipe.is_some()) {
        current.map(|f| f.placement.clone()).ok_or_else(|| error("the pipe edit session ended"))?
    } else {
        Placement::from_matrix(frame)?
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
        result: None,
        smooth_star_points: false,
        smooth_star_seams: false,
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
    let built = pipe.rebuild(&authoring.state)?;
    let diameter = pipe.settings.diameter;
    install(s, &authoring.frame, pipe, built, diameter)
}
