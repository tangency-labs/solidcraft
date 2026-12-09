use super::super::*;
use super::{Event, InterfaceKind, model_error};

fn scattering(task: &TransportContext<'_>, index: usize) -> job::Result<crate::transmission::subsurface::Subsurface> {
    task.options
        .dielectrics
        .get(index)
        .and_then(|input| input.subsurface)
        .filter(|scattering| scattering.active())
        .ok_or_else(|| invalid("CPU hard-source HG receiver lost its medium"))
}

pub(super) fn gather(task: &TransportContext<'_>, state: &mut State, event: Event) -> job::Result<Option<Vec3>> {
    match event {
        Event::Interface(event) => {
            let input = task.options.dielectrics.get(event.index).ok_or_else(|| invalid("CPU rough photon receiver disappeared"))?;
            let outward = if event.kind == InterfaceKind::SheetInternal { -event.geometric } else { event.geometric };
            let side = if event.kind == InterfaceKind::Closed {
                0
            } else if outward.dot(event.canonical) > 0.0 {
                1
            } else {
                -1
            };
            super::super::super::caustics::gather_rough(
                task,
                &mut state.caustic_gather,
                super::super::super::caustics::RoughReceiver {
                    position: event.position,
                    canonical: event.canonical,
                    geometric: event.geometric,
                    normal: event.normal,
                    incident: event.incident,
                    body: input.body_index,
                    side,
                    model: input.model.unwrap_or_default(),
                    ni: event.ni,
                    nt: event.nt,
                    wavelength_nm: event.wavelength_nm,
                },
            )
        }
        Event::Medium { index, position, incoming } => {
            let input = task.options.dielectrics.get(index).ok_or_else(|| invalid("CPU HG photon receiver disappeared"))?;
            super::super::super::caustics::gather_volume(
                task,
                &mut state.caustic_gather,
                position,
                input.body_index,
                incoming,
                scattering(task, index)?,
            )
        }
    }
}

pub(super) fn response(task: &TransportContext<'_>, state: &State, event: Event, direction: Vec3) -> job::Result<(f64, Option<usize>)> {
    match event {
        Event::Interface(event) => {
            let geometric_cosine = direction.dot(event.geometric);
            if direction.dot(event.normal) * geometric_cosine <= 0.0
                || (event.kind == InterfaceKind::SheetExternal && geometric_cosine <= 0.0)
                || (event.kind == InterfaceKind::SheetInternal && geometric_cosine >= 0.0)
            {
                return Ok((0.0, None));
            }
            let input = task.options.dielectrics.get(event.index).ok_or_else(|| invalid("CPU hard-source glass material disappeared"))?;
            let value = input
                .model
                .unwrap_or_default()
                .evaluate_projected(event.incident, direction, event.normal, event.ni, event.nt, event.wavelength_nm)
                .map_err(model_error)?
                .value;
            let medium = if event.kind != InterfaceKind::Closed {
                None
            } else if geometric_cosine > 0.0 {
                current(state.optical.as_ref().ok_or_else(|| invalid("CPU hard-source optical stack missing"))?)?
            } else {
                event.next_medium
            };
            Ok((value, medium))
        }
        Event::Medium { index, incoming, .. } => {
            Ok((scattering(task, index)?.phase(incoming.dot(direction).clamp(-1.0, 1.0)).map_err(model_error)?, Some(index)))
        }
    }
}
