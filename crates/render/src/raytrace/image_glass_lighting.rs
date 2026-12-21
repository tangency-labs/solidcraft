//! Cooperative hard-source connections at physical optical and HG vertices.
//! Finite emitters and environment endpoints retain their BSDF-only technique.
use super::*;

#[path = "image_glass_lighting/advance.rs"]
mod advance;
#[path = "image_glass_lighting/response.rs"]
mod response;
#[path = "image_glass_lighting/shadow.rs"]
mod shadow;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum InterfaceKind {
    Closed,
    SheetExternal,
    SheetInternal,
}
#[derive(Clone, Copy)]
pub(super) struct Interface {
    pub index: usize,
    pub position: Vec3,
    pub canonical: Vec3,
    pub normal: Vec3,
    pub geometric: Vec3,
    pub incident: Vec3,
    pub ni: f64,
    pub nt: f64,
    pub next_medium: Option<usize>,
    pub wavelength_nm: f64,
    pub kind: InterfaceKind,
}
#[derive(Clone, Copy)]
pub(super) enum Event {
    Interface(Interface),
    Medium { index: usize, position: Vec3, incoming: Vec3 },
}
impl Event {
    fn position(self) -> Vec3 {
        match self {
            Self::Interface(event) => event.position,
            Self::Medium { position, .. } => position,
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Gather,
    Directional,
    Punctual,
    Trace,
    Resolve,
    Select,
    Emitters,
    Add,
    Done,
}
pub(super) struct Context {
    event: Event,
    phase: Phase,
    after_shadow: Phase,
    light: usize,
    pending: Vec3,
    medium: Option<usize>,
    from: Vec3,
    endpoint: Option<Vec3>,
    visibility: Option<Ray>,
    hit: Option<super::super::super::Hit>,
    selector: usize,
    selected: Option<usize>,
    interfaces: u8,
    emitter: usize,
}
#[cfg(test)]
impl Context {
    pub(super) fn pending_probe(&self) -> Option<(u8, Vec3)> {
        (self.phase == Phase::Add).then_some({
            (
                match self.event {
                    Event::Interface(event) => match event.kind {
                        InterfaceKind::Closed => 1,
                        InterfaceKind::SheetExternal => 2,
                        InterfaceKind::SheetInternal => 3,
                    },
                    Event::Medium { .. } => 4,
                },
                self.pending,
            )
        })
    }
}
fn model_error(error: impl std::fmt::Display) -> JobError {
    JobError::new(ErrorCode::InvalidScene, error.to_string())
}
pub(super) fn begin(task: &TransportContext<'_>, state: &mut State, event: Event) -> bool {
    if !vertex_lighting(task, state)
        || (task.caustics.is_empty() && task.lights.lights().is_empty() && task.options.punctual_lights.as_ref().is_none_or(Vec::is_empty))
    {
        return false;
    }
    state.caustic_gather = Default::default();
    state.glass_lighting = Some(Context {
        event,
        phase: if task.caustics.is_empty() { Phase::Directional } else { Phase::Gather },
        after_shadow: Phase::Directional,
        light: 0,
        pending: Vec3::ZERO,
        medium: None,
        from: event.position(),
        endpoint: None,
        visibility: None,
        hit: None,
        selector: 0,
        selected: None,
        interfaces: 0,
        emitter: 0,
    });
    state.stage = Stage::GlassLighting;
    true
}
pub(super) fn step(task: &mut TransportContext<'_>, state: &mut State) -> job::Result<()> {
    let mut context = state.glass_lighting.take().ok_or_else(|| invalid("CPU hard-source vertex context missing"))?;
    let result = advance::advance(task, state, &mut context);
    if result.is_ok() && context.phase == Phase::Done {
        return match context.event {
            Event::Interface(event) if event.kind == InterfaceKind::SheetInternal => advanced::resume_sheet(task, state, event),
            Event::Interface(event) => advanced::resume_surface(task, state, event),
            Event::Medium { index, position, incoming } => scattering::resume(task, state, index, position, incoming),
        };
    }
    state.glass_lighting = Some(context);
    result
}
