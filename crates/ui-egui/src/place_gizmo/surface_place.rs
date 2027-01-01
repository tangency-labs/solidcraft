//! Place Surface on Part: the marker moves where the pattern starts, the ring turns it (#45633).
//!
//! The marker stands at the pattern's origin and is picked up onto corners, holes and faces as a
//! click on Origin is. The ring lies in the mapping plane, its grip along U, and writes Turn. Placing
//! the pattern on the part is what the window is for, so the handles are on whatever the
//! Placement handles preference says, as Frame Member's are.

use cad_values::Vec3;
use solidcraft_engine::geom::prelude::*;

use super::{PlaceSource, Spec, Turn, angle_of, one, stepped};
use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};
use crate::dialogs_surface_place as tool;

pub(super) static SPEC: Spec = Spec {
    name: "surface_place",
    serves: |_, d| tool::form(d).is_some(),
    snap_commands: &[],
    move_tip: "render.surface_place.move_tip",
    many: false,
    place: PlaceSource::Own {
        places: |_, d| one(tool::shown(d).map(|(origin, _, _, normal)| (origin, normal))),
        move_to: |app, d, hits, _| tool::move_origin(app, d, hits),
    },
    click: None,
    // (one repeat is outlined the whole time: `dialogs_surface_place::overlay`)
    footprint: |_, _, _, _| Vec::new(),
    freedom: super::anywhere,
    turn: Some(Turn {
        tip: "render.surface_place.ring_tip",
        reach: |_, d| tool::shown(d).map(|(_, u, ..)| u.len()),
        angle,
        set,
        readout: Some(|app, d| tool::turned(app, d).unwrap_or(0.0)),
    }),
};

/// Rotation step without a modifier (degrees).
const STEP_DEG: f64 = 5.0;

fn angle(_: &SolveApp, d: &Dialog, n: Vec3) -> f64 {
    tool::shown(d).map_or(0.0, |(_, u, ..)| angle_of(u, n))
}

/// Turn is counted from where U runs without it, so a grip on an edge's own line is a round value.
fn set(app: &SolveApp, d: &mut Dialog, n: Vec3, raw: f64, free: bool) -> f64 {
    let Some(was) = tool::turned(app, d) else { return raw };
    let base = angle(app, d, n) - was;
    let turn = (raw - base).to_degrees();
    let turn = (turn + 180.0).rem_euclid(360.0) - 180.0;
    let degrees = (stepped(turn, STEP_DEG, free) * 100.0).round() / 100.0;
    if let Kind::SurfacePlace(form) = &mut d.kind {
        form.turn = if degrees == 0.0 { String::new() } else { format!("{degrees} deg") };
    }
    tool::sync(app, d);
    base + degrees.to_radians()
}
