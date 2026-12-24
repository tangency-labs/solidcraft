//! What a sketch on a sheet metal panel keeps its place from (#39066). Its coordinates are the flat
//! pattern's, whose origin stays with the panel the sheet was made from: where the sheet grows
//! between the two, that origin moves along the panel. The sketch is held to the panel's own bend
//! instead, by the bend's place in the flat pattern when the sketch was attached.

use crate::sheet_surface_convert::{SheetPart, flat_anchors};
use crate::{ModelBody, ModelState, SurfaceSheet};
use cad_geom::det::DetMath;
use cad_values::Vec2;
use serde::{Deserialize, Serialize};
use solidcraft_feature_sheet_metal::{Development, JointKind, Surface};
use solidcraft_geom::prelude::*;

/// Where a panel is held in the flat pattern, in the coordinates a sketch on its face is drawn in:
/// from the flat's origin, square onto the line of each bend and seam on the way to the panel. A
/// panel the flat is laid out from is held at the flat's origin itself.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BendHold {
    pub at: [f64; 2],
    /// The way the last bend runs (a unit vector).
    pub along: [f64; 2],
}

impl BendHold {
    /// Held at the flat's origin itself, as every sketch without a hold is: nothing to keep.
    pub(crate) fn is_flat_origin(&self) -> bool {
        self.at == [0., 0.] && self.along[0] == 1.
    }

    pub(crate) fn is_valid(&self) -> bool {
        self.at.iter().all(|v| v.is_finite() && v.abs() <= 1e9)
            && self.along.iter().all(|v| v.is_finite())
            && (self.along[0].det_hypot(self.along[1]) - 1.).abs() <= 1e-6
    }

    /// `coordinates` and `x_axis`, given when the panel was held at `self`, now that it is at `now`:
    /// as far from the bend, and as far along it, as they were.
    pub(crate) fn carried(&self, now: &BendHold, coordinates: [f64; 2], x_axis: [f64; 2]) -> ([f64; 2], [f64; 2]) {
        if self == now {
            return (coordinates, x_axis);
        }
        let [a, b] = [self.along, now.along].map(|v| Vec2::new(v[0], v[1]));
        let (cos, sin) = (a.dot(b), a.cross(b));
        let turn = |v: [f64; 2]| [v[0] * cos - v[1] * sin, v[0] * sin + v[1] * cos];
        let from = turn([coordinates[0] - self.at[0], coordinates[1] - self.at[1]]);
        ([now.at[0] + from[0], now.at[1] + from[1]], turn(x_axis))
    }
}

/// Where the panel whose face `face` of `body` is lies held in the flat pattern. `None` for a face
/// that is no panel's, or of a body its sheet did not build as it is.
pub(crate) fn hold_of(state: &ModelState, body: &ModelBody, face: usize) -> Option<BendHold> {
    body.sketch_frame(face)?;
    let sheet = state.surface_sheets.iter().find(|s| s.body == body.name || s.body == body.definition_name())?;
    if sheet.parts.len() != body.body.face_count() {
        return None;
    }
    let SheetPart::Cap { panel, surface } = &sheet.parts.get(face)?.as_ref()?.part else { return None };
    let panel = sheet.sheet.panels.iter().position(|p| &p.name == panel)?;
    let dev = sheet.develop().ok()?;
    let (at, along) = held_in_flat(sheet, &dev, panel)?;
    // The coordinates of the panel's face on the sheet's surface are the flat's mirrored, as
    // `cap_frame` gives them.
    let side = if *surface { -1. } else { 1. };
    Some(BendHold { at: [at.x, at.y * side], along: [along.x, along.y * side] }).filter(BendHold::is_valid)
}

/// The place and way `panel` is held at in the flat `dev` ([`BendHold`]), walking the bends and
/// seams out from the panel the flat was taken from.
fn held_in_flat(sheet: &SurfaceSheet, dev: &Development, panel: usize) -> Option<(Vec2, Vec2)> {
    let anchors = flat_anchors(&sheet.sheet, &sheet.places, &sheet.flat);
    let own = |i: usize| sheet.places.get(i).copied().flatten() == Some(sheet.flat);
    let root = anchors.iter().find(|(i, _)| own(*i)).or(anchors.first())?.0;
    let mut held: Vec<Option<(Vec2, Vec2)>> = vec![None; sheet.sheet.panels.len()];
    *held.get_mut(root)? = Some((Vec2::ZERO, Vec2::new(1., 0.)));
    let mut queue = std::collections::VecDeque::from([root]);
    while let Some(from) = queue.pop_front() {
        let at = held.get(from).copied().flatten()?;
        if from == panel {
            return Some(at);
        }
        for joint in &sheet.sheet.joints {
            if matches!(joint.kind, JointKind::Rip(_)) {
                continue;
            }
            let to = match (joint.a.panel == from, joint.b.panel == from) {
                (true, false) => &joint.b,
                (false, true) => &joint.a,
                _ => continue,
            };
            if held.get(to.panel).is_none_or(Option::is_some) {
                continue;
            }
            let place = dev.placements.get(to.panel).copied().flatten()?;
            // A roll's lines are drawn on its own surface, not in the flat: what comes after the
            // roll is held from its own line.
            let next = if matches!(sheet.sheet.panels.get(to.panel)?.surface, Surface::Plane) {
                let (origin, along) = (place.point(to.origin), place.vector(to.dir));
                (origin + along * (at.0 - origin).dot(along), along)
            } else {
                at
            };
            *held.get_mut(to.panel)? = Some(next);
            queue.push_back(to.panel);
        }
    }
    None
}
