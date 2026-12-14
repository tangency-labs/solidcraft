use super::super::*;
use super::{
    Context, Phase,
    response::gather,
    shadow::{attenuate, queue},
};

pub(super) fn advance(task: &mut TransportContext<'_>, state: &mut State, context: &mut Context) -> job::Result<()> {
    if context.phase == Phase::Trace {
        let looks = &task.looks;
        let inputs = &task.options.dielectrics;
        let result = state
            .cursor
            .as_mut()
            .ok_or_else(|| invalid("CPU hard-source shadow cursor missing"))?
            .step_ordered(task.bvh.as_ref().ok_or_else(|| invalid("CPU hard-source shadow BVH missing"))?, task.work, task.cancel, |new, old| {
                let optical = |hit: super::super::super::super::Hit| {
                    looks.get(hit.primitive_index).is_some_and(|look| inputs.iter().any(|input| input.body_index == look.body_index))
                };
                match (optical(new), optical(old)) {
                    (false, true) => true,
                    (true, false) => false,
                    _ => new.primitive_index < old.primitive_index,
                }
            })
            .map_err(error)?;
        if let Some(hit) = result {
            state.cursor = None;
            context.hit = hit;
            context.phase = Phase::Resolve;
        }
        return Ok(());
    }
    task.work.tick(task.cancel).map_err(error)?;
    match context.phase {
        Phase::Gather => {
            if let Some(value) = gather(task, state, context.event)? {
                state.radiance += multiply(state.throughput, value);
                super::super::super::super::lighting::validate_radiance(state.radiance).map_err(error)?;
            } else {
                context.phase = Phase::Directional;
            }
        }
        Phase::Directional => {
            if let Some(light) = task.lights.lights().get(context.light) {
                context.light += 1;
                queue(task, state, context, light.direction(), light.color() * light.intensity(), None, Phase::Directional)?;
            } else {
                context.light = 0;
                context.phase = Phase::Punctual;
            }
        }
        Phase::Punctual => {
            if let Some(input) = task.options.punctual_lights.as_ref().and_then(|lights| lights.get(context.light)) {
                context.light += 1;
                let sample = input.light().map_err(error)?.sample(context.event.position()).map_err(error)?;
                if let Some(why) = sample.omitted {
                    match why {
                        super::super::super::super::punctual::OmittedSample::NearSource => {
                            task.punctual_diagnostics.near_source = task.punctual_diagnostics.near_source.saturating_add(1);
                        }
                        super::super::super::super::punctual::OmittedSample::RadianceLimit => {
                            task.punctual_diagnostics.radiance_limit = task.punctual_diagnostics.radiance_limit.saturating_add(1);
                        }
                    }
                } else {
                    queue(
                        task,
                        state,
                        context,
                        sample.direction,
                        sample.incident_linear_srgb,
                        Some(Vec3::new(input.position_mm[0], input.position_mm[1], input.position_mm[2])),
                        Phase::Punctual,
                    )?;
                }
            } else {
                context.phase = Phase::Done;
            }
        }
        Phase::Resolve => {
            if let Some(raw) = context.hit {
                let ray = state.shadow_ray.ok_or_else(|| invalid("CPU hard-source visibility ray missing"))?;
                let hit = PreparedScene {
                    bvh: task.bvh.as_ref().ok_or_else(|| invalid("CPU hard-source visibility BVH missing"))?,
                    primitives: task.looks,
                    source: task.scene,
                }
                .resolve_hit(ray, raw)
                .map_err(error)?;
                attenuate(task, context, hit.position)?;
                context.selector = 0;
                context.selected = None;
                context.phase = Phase::Select;
            } else {
                if let Some(endpoint) = context.endpoint {
                    attenuate(task, context, endpoint)?;
                } else if context.medium.is_some() {
                    return Err(invalid("CPU hard-source shadow escaped its certified current medium"));
                }
                context.phase = Phase::Emitters;
            }
        }
        Phase::Select => {
            let ray = state.shadow_ray.ok_or_else(|| invalid("CPU hard-source visibility ray missing"))?;
            let hit = PreparedScene {
                bvh: task.bvh.as_ref().ok_or_else(|| invalid("CPU hard-source visibility BVH missing"))?,
                primitives: task.looks,
                source: task.scene,
            }
            .resolve_hit(ray, context.hit.ok_or_else(|| invalid("CPU hard-source visibility hit missing"))?)
            .map_err(error)?;
            if let Some(input) = task.options.dielectrics.get(context.selector) {
                if input.body_index == hit.body_index && input.body_name == hit.body_name {
                    context.selected = Some(context.selector);
                    context.selector = task.options.dielectrics.len();
                } else {
                    context.selector += 1;
                }
                return Ok(());
            }
            if let Some(index) = context.selected {
                let input = task.options.dielectrics.get(index).ok_or_else(|| invalid("CPU hard-source sheet material disappeared"))?;
                if input.boundary == job::DielectricBoundary::ThinSheet
                    && input.shadow_transmission
                    && input.model.unwrap_or_default().roughness == 0.0
                {
                    let (_, _, transmission) = dielectric::modeled_sheet(ray.direction(), hit.oriented_geometric_normal(), input).map_err(error)?;
                    context.pending = multiply(context.pending, transmission);
                    context.interfaces = context
                        .interfaces
                        .checked_add(1)
                        .filter(|count| *count <= 16)
                        .ok_or_else(|| invalid("CPU hard-source shadow exceeds sixteen thin interfaces"))?;
                    if context.pending != Vec3::ZERO {
                        let (next_ray, next_cursor) = interface_cursor(task, index, hit, ray.direction(), context.endpoint, false)?;
                        state.shadow_ray = Some(next_ray);
                        state.cursor = Some(next_cursor);
                        context.phase = Phase::Trace;
                        return Ok(());
                    }
                }
            }
            // A delta-source connection cannot bend through another closed
            // interface. Those missing source paths belong to the photon map.
            context.pending = Vec3::ZERO;
            context.phase = Phase::Add;
        }
        Phase::Emitters => {
            if let Some(input) = task.options.area_lights.as_ref().and_then(|lights| lights.get(context.emitter)) {
                context.emitter += 1;
                let rectangle = Rectangle::new(input).map_err(error)?;
                if !rectangle.on_plane(context.event.position())
                    && rectangle
                        .intersect(context.visibility.ok_or_else(|| invalid("CPU hard-source analytic visibility ray missing"))?)
                        .map_err(error)?
                        .is_some()
                {
                    context.pending = Vec3::ZERO;
                    context.phase = Phase::Add;
                }
            } else {
                context.phase = Phase::Add;
            }
        }
        Phase::Add => {
            state.radiance += context.pending;
            super::super::super::super::lighting::validate_radiance(state.radiance).map_err(error)?;
            state.shadow_ray = None;
            context.phase = context.after_shadow;
        }
        Phase::Done => {}
        Phase::Trace => return Err(invalid("CPU hard-source shadow bypassed its cooperative cursor")),
    }
    Ok(())
}
