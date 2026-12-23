use super::super::*;
use super::worker::Worker;

#[derive(Clone, Copy)]
pub(super) struct Source<'a> {
    caustics: &'a [caustics::Task],
    pub(super) progressive: Option<&'a Progressive>,
    glass: &'a [super::super::super::glass_mesh::Task],
    environment: Option<&'a crate::lighting::environment_input::EnvironmentState>,
    scene: &'a ProductScene,
    request: &'a ImageRequest,
    pub(super) options: &'a RaytraceOptions,
    pub(super) cancel: &'a CancelToken,
    lights: &'a Lighting,
    emissions: &'a [(usize, super::super::super::emission::Emission)],
    effects: &'a [(usize, crate::surface_patterns::PreparedEffect)],
    clip: (f64, f64),
    looks: &'a [Look],
    bvh: Option<&'a Bvh>,
    pub(super) certificates: Option<&'a [Option<Certificate>; MAX_OVERRIDES]>,
    pub(super) anisotropic_targets: &'a [Option<PlanarTarget>; 2],
    pub(super) preserves_display: bool,
}

impl<'a> Source<'a> {
    pub(super) fn new(task: &'a ImageTask) -> Self {
        Self {
            caustics: &task.caustics,
            progressive: task.progressive.as_ref(),
            glass: &task.glass,
            environment: task.environment.as_ref(),
            scene: &task.scene,
            request: &task.request,
            options: &task.options,
            cancel: &task.cancel,
            lights: &task.lights,
            emissions: &task.emissions,
            effects: &task.effects,
            clip: task.clip,
            looks: &task.looks,
            bvh: task.bvh.as_ref(),
            certificates: task.optical.first().map(|optical| &optical.certificates),
            anisotropic_targets: &task.anisotropic_targets,
            preserves_display: task.preserves_display(),
        }
    }

    pub(super) fn context<'b>(&'b self, worker: &'b mut Worker, pixel: usize) -> TransportContext<'b> {
        TransportContext {
            maps: &mut worker.maps,
            aging: &mut worker.aging,
            caustics: self.caustics,
            punctual_diagnostics: &mut worker.diagnostics,
            progressive: self.progressive,
            glass: self.glass,
            environment: self.environment,
            scene: self.scene,
            request: self.request,
            options: self.options,
            cancel: self.cancel,
            lights: self.lights,
            emissions: self.emissions,
            effects: self.effects,
            work: &mut worker.work,
            clip: self.clip,
            pupil_sample: None,
            looks: self.looks,
            bvh: self.bvh,
            pixel,
            spatial: 0,
            primary_coverage: 0,
            completed: None,
        }
    }
}
