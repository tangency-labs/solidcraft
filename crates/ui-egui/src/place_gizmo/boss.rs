//! Boss: the marker moves the boss across the model and snaps to sketch points, so a screw boss
//! lands on the centre of a circle drawn for it. A boss is round: no ring.
//!
//! With several places in one feature, each boss has its own marker: a drag moves that one and a
//! click takes it out. Bosses at the points of a sketch have none: their place is the point's.

use cad_values::Vec3;
use solidcraft_engine::Sel;

use super::{Place, PlaceSource, Spec, circle, face_pick, input_frame, len};
use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};
use crate::dialogs_plastic::{Pl, Placement};
use crate::viewport::Hit;

pub(super) static SPEC: Spec = Spec {
    name: "boss",
    serves: |app, d| super::on(app) && matches!(d.kind, Kind::Plastic(Pl::Boss { placement: Placement::Single, .. })),
    snap_commands: &["plastic.boss"],
    move_tip: "Drag to move the boss across the model. It snaps to sketch points on the face.",
    many: false,
    place: PlaceSource::Input(0),
    click: None,
    footprint,
    freedom: super::anywhere,
    turn: None,
};

/// The markers of several bosses in one feature.
pub(super) static SEVERAL: Spec = Spec {
    name: "boss",
    serves: |app, d| super::on(app) && matches!(d.kind, Kind::Plastic(Pl::Boss { placement: Placement::Several, .. })),
    snap_commands: &[],
    move_tip: "ui.boss_several_tip",
    many: true,
    place: PlaceSource::Own { places, move_to },
    click: Some(|_, d, key| {
        if let Some(input) = d.inputs.first_mut().filter(|i| key < i.items.len()) {
            input.items.remove(key);
            d.error = None;
        }
    }),
    footprint,
    freedom: super::anywhere,
    turn: None,
};

/// Each picked place, growing out of its face.
fn places(app: &SolveApp, d: &Dialog) -> Vec<Place> {
    let count = d.inputs.first().map_or(0, |i| i.items.len());
    (0..count).filter_map(|key| input_frame(app, d, 0, key).map(|(base, n)| Place { key, base, n })).collect()
}

/// The boss at `key` moved to the place a click with `hits` would take.
fn move_to(app: &SolveApp, d: &mut Dialog, hits: &[Hit], key: usize) -> bool {
    let Some(to @ Sel::Face { .. }) = face_pick(app, d, hits) else { return false };
    let Some(item) = d.inputs.first_mut().and_then(|i| i.items.get_mut(key)) else { return false };
    *item = to;
    d.error = None;
    true
}

/// The boss's outer circle.
fn footprint(app: &SolveApp, d: &Dialog, base: Vec3, n: Vec3) -> Vec<Vec3> {
    let Kind::Plastic(Pl::Boss { diameter, .. }) = &d.kind else { return Vec::new() };
    circle(base, n, len(app, diameter) * 0.5)
}

#[cfg(test)]
#[path = "boss_tests.rs"]
mod tests;
