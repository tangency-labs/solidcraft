//! Hole: a marker on each Single hole placed on a face drags it across the model, snapping as a
//! pick does (sketch points on the face, the face's middle and its round edges' centres when Create
//! Hole › Snap to face and edge centres is on), and a click on a marker takes the hole out, as the
//! hole's own handle from #2912 did. Behind Create Hole › Move holes by clicking or dragging, not the
//! shared Placement handles setting. No ring: a hole has nothing to turn. Holes on sketch points
//! (Multiple) have no markers: their place is the point's.
//!
//! Reference edges (#37) place the first hole: with one picked, its marker has two arms along the
//! edge and drags the hole along it at its distance; with two, the marker has its four arms again
//! and a drag sets both distances. Any other hole in the dialog moves anywhere.
//!
//! With Create Hole › Several holes on one face (#12480), each hole on a face has its own marker:
//! a drag moves that hole only (onto a face with other holes too) and a click takes that one out.

use cad_values::Vec3;
use solidcraft_engine::Sel;
use solidcraft_engine::geom::prelude::*;

use super::{Freedom, Place, PlaceSource, Spec, circle, face_pick_hit, vec3_of};
use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};
use crate::viewport::Hit;

pub(crate) mod sizes;

pub(super) static SPEC: Spec = Spec {
    name: "hole",
    serves: |app, d| app.preferences.hole_moves && matches!(&d.kind, Kind::Hole { opts, .. } if !opts.multiple),
    snap_commands: &[],
    move_tip: "Drag to move the hole; click to remove it",
    many: true,
    place: PlaceSource::Own { places, move_to },
    click: Some(|app, d, key| {
        if crate::hole_place::several(app, d) {
            crate::hole_place::several_change_item(&app.session, d, key, None);
        } else {
            crate::hole_place::remove_place(d, &app.session, key);
        }
    }),
    footprint,
    freedom: |app, d, key| crate::hole_refs::freedom(&app.session, d, key),
    turn: None,
};

/// The holes placed so far, each at its face place with the face's outward normal (on a curved
/// face, the normal where the hole is). A hole being edited whose face is gone keeps its place
/// and the `direction` the edit restored, as a Rest's frame does, so it still has a marker. When a
/// face takes several holes, each pick on it is a hole with its own marker.
fn places(app: &SolveApp, d: &Dialog) -> Vec<Place> {
    let s = &app.session;
    let held = if crate::hole_place::several(app, d) {
        let items = d.inputs.first().map(|inp| inp.items.as_slice()).unwrap_or_default();
        crate::hole_place::several_places(s, items)
            .into_iter()
            .filter_map(|i| match items.get(i) {
                Some(Sel::Face { point, .. }) => Some((i, *point)),
                _ => None,
            })
            .collect()
    } else {
        crate::hole_place::places(s, d)
    };
    held.into_iter()
        .filter_map(|(key, base)| {
            let Some(Sel::Face { body, index, .. }) = d.inputs.first()?.items.get(key) else { return None };
            let n = crate::dialogs::planar_face(s, body, *index)
                .map(|(_, n)| n)
                .or_else(|| {
                    // A curved face: its normal where the hole is.
                    let m = crate::open_meshing::session_world(s).body(body)?.mesh();
                    crate::dialogs_assembly::face_normal_near(&m, u32::try_from(*index).ok()?, base)
                })
                .or_else(|| d.extra.get("direction").and_then(vec3_of))
                .and_then(|n| n.normalized())?;
            Some(Place { key, base, n })
        })
        .collect()
}

/// The hole at `key` moved to the face place a click with `hits` would take (snapped as the
/// pick is), unless that face already has another hole and takes only one; held by a reference
/// edge, as far along the edge as the pick is, and where the edge's line leaves the face first,
/// refused with why.
fn move_to(app: &SolveApp, d: &mut Dialog, hits: &[Hit], key: usize) -> bool {
    let s = &app.session;
    let Some((hit, to)) = face_pick_hit(app, d, hits) else { return false };
    crate::dialogs::keep_picked_point(d, &hit, &to);
    match crate::hole_refs::freedom(s, d, key) {
        Freedom::Plane if crate::hole_place::several(app, d) => crate::hole_place::several_change_item(s, d, key, Some(to)),
        Freedom::Plane => crate::hole_place::move_place(d, s, key, to),
        Freedom::Line(_) => match to {
            Sel::Face { point, .. } => match crate::hole_refs::drag_to(s, d, key, point) {
                Ok(()) => true,
                // As a pick there says (see `hole_place::pick_moves`), until the inputs change.
                Err(crate::hole_refs::Stuck::OffFace) => {
                    d.refuse(app, crate::hole_place::HELD_OFF_ITS_LINE.to_string());
                    false
                }
                Err(crate::hole_refs::Stuck::Not) => false,
            },
            _ => false,
        },
    }
}

/// The hole's mouth on the face: the counterbore's or countersink's diameter there, else the bore's
/// (a tapped hole's tap drill), each as it is cut with the print allowance (#36051).
fn footprint(app: &SolveApp, d: &Dialog, base: Vec3, n: Vec3) -> Vec<Vec3> {
    let Kind::Hole { diameter, kind, cb_diameter, cb_depth, cs_diameter, opts, .. } = &d.kind else { return Vec::new() };
    let mouth = |doc: &solidcraft_engine::doc::Document| {
        let eval = crate::dialogs_hole::as_cut(doc);
        match kind {
            1 => crate::dialogs_hole::rim_diameter(doc, opts, 1, [cb_diameter, cb_depth], crate::dialogs_hole::entry_shift(d), &eval),
            2 => crate::dialogs_hole::recess_diameter(doc, opts, 2, cs_diameter, &eval),
            _ => crate::dialogs_hole::bore_diameter(doc, diameter, opts, &eval),
        }
    };
    // With the parameters as the window's fields change them (#41261).
    let doc = &app.session.doc;
    let mouth = crate::hole_params::values(doc, &d.kind).as_ref().and_then(mouth).or_else(|| mouth(doc));
    circle(base, n, mouth.unwrap_or(0.0).abs() * 0.5)
}

#[cfg(test)]
#[path = "hole_tests.rs"]
mod tests;
