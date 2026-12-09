use super::super::*;
use super::{Context, Event, Phase, model_error, response::response};

fn cursor(task: &TransportContext<'_>, state: &State, event: Event, ray: Ray) -> job::Result<TraceCursor> {
    match event {
        Event::Interface(event) => {
            let region = task.glass.first().ok_or_else(|| invalid("CPU hard-source optical certificate missing"))?.region(event.index)?;
            Ok(TraceCursor::from_plane(ray, region.primitive_begin..region.primitive_end, unmapped(task, state)?.vertices))
        }
        Event::Medium { .. } => Ok(TraceCursor::new(ray, false)),
    }
}

pub(super) fn queue(
    task: &TransportContext<'_>,
    state: &mut State,
    context: &mut Context,
    direction: Vec3,
    radiance: Vec3,
    endpoint: Option<Vec3>,
    next: Phase,
) -> job::Result<()> {
    let (value, medium) = response(task, state, context.event, direction)?;
    context.pending = multiply(state.throughput, radiance) * value;
    super::super::super::super::lighting::validate_radiance(context.pending).map_err(error)?;
    context.after_shadow = next;
    if context.pending == Vec3::ZERO {
        context.phase = next;
        return Ok(());
    }
    let position = context.event.position();
    let (direction, far) = if let Some(endpoint) = endpoint {
        let delta = endpoint - position;
        let distance = delta.len();
        if !distance.is_finite() || distance.next_down() <= 0.0_f64.next_up() || delta.dot(direction) <= 0.0 {
            return Err(invalid("CPU hard-source finite physical shadow collapsed"));
        }
        (delta, distance.next_down())
    } else {
        (direction, super::super::super::super::MAX_DISTANCE_MM)
    };
    let ray = Ray::new(position, direction, 0.0_f64.next_up(), far).map_err(error)?;
    state.cursor = Some(cursor(task, state, context.event, ray)?);
    state.shadow_ray = Some(ray);
    context.medium = medium;
    context.from = position;
    context.endpoint = endpoint;
    context.visibility = Some(ray);
    context.hit = None;
    context.interfaces = 0;
    context.emitter = 0;
    context.phase = Phase::Trace;
    Ok(())
}

pub(super) fn attenuate(task: &TransportContext<'_>, context: &mut Context, to: Vec3) -> job::Result<()> {
    if let Some(index) = context.medium {
        let input = task.options.dielectrics.get(index).ok_or_else(|| invalid("CPU hard-source shadow medium disappeared"))?;
        let distance = context.from.dist(to);
        context.pending = multiply(context.pending, dielectric::attenuation(input.absorption_per_mm, distance).map_err(error)?);
        if let Some(scattering) = input.subsurface.filter(|scattering| scattering.active()) {
            context.pending = context.pending * scattering.survival(distance).map_err(model_error)?;
        }
    }
    context.from = to;
    Ok(())
}
