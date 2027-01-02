//! The outline of a sketched face that has become part of a wider one (#14525).
//!
//! 0.30.1's kernel could leave two flush faces apart: a rib joined to a wall ended a hair off the
//! wall's own end. A sketch on the rib's end, and the cut made from it, then meant the rib alone.
//! Built today the two ends are one face, which answers to the rib's name as an alias, so its
//! whole outline would hand the cut the wall as well.
//!
//! Such a face is an extrude's cap, and the sides that extrude made still bound its part of the
//! wider face. Where they leave one gap, and the extrude's own sketch has the straight line that
//! ran there, that line closes the part: every point of it is known exactly. A part that cannot
//! be told this way is not guessed.

use std::collections::BTreeSet;

use cad_values::{Plane, Vec2};
use solidcraft_geom::prelude::*;
use solidcraft_sketch::{CurveKind, LinkGeom, LinkKind};

use super::Resolved;
use crate::{Document, FaceAnchor, FeatureKind, ModelState};

/// What a sketch on a face of the old kernel is given of the face it finds.
pub(super) enum Part {
    /// The face is still the one that was sketched on.
    Whole,
    /// The outline of the sketched face alone, and the names of its edges (none for the line that
    /// closes it).
    Own(Vec<LinkGeom>, Vec<String>),
    /// The face is part of a wider one now, and which part can't be told exactly.
    Unknown,
}

/// The part of the face `resolved` projects onto `plane` that the sketch's attachment `anchor`
/// names, for a design of 0.30.1's kernel ([`FaceAnchor::old_kernel_frame`]). A sketch made since
/// is attached to the wider face by that face's own name and keeps all of it.
pub(super) fn sketched_part(doc: &Document, st: &ModelState, plane: &Plane, kind: LinkKind, anchor: &FaceAnchor, resolved: &Resolved) -> Part {
    let (true, LinkKind::Project, Some(face)) = (anchor.old_kernel_frame, kind, resolved.face_index) else { return Part::Whole };
    // The body `resolved` counts its faces on: a piece split off the attached one may hold the face.
    let Some(body) = doc.anchored_body(st, &anchor.target) else { return Part::Whole };
    let names = crate::naming::names(body);
    let written = crate::persistent_name::written_now(&anchor.target.name);
    let (Some(now), Some(info)) = (names.faces.get(face), names.info.get(face)) else { return Part::Whole };
    if now.as_str() == &*written || !info.aliases.iter().any(|alias| alias.as_str() == &*written) {
        return Part::Whole;
    }
    let tolerance = (body.body.size() * 1e-7).max(1e-6);
    match own_outline(doc, st, plane, &written, now, resolved, tolerance) {
        Some((geom, edges)) => Part::Own(geom, edges),
        None => Part::Unknown,
    }
}

/// The outline of the cap `name` within the face `now`: the edges the cap's extrude made, closed
/// by the one line of its sketch that no edge stands for any more.
#[allow(clippy::too_many_arguments)]
fn own_outline(
    doc: &Document,
    st: &ModelState,
    plane: &Plane,
    name: &str,
    now: &str,
    resolved: &Resolved,
    tolerance: f64,
) -> Option<(Vec<LinkGeom>, Vec<String>)> {
    let maker = crate::persistent_name::made_by(name)?;
    let made = format!("F{maker}:");
    if !matches!(name.strip_prefix(&made)?, "top" | "bottom" | "start") || resolved.edge_names.len() != resolved.geom.len() {
        return None;
    }
    let side = format!("{made}side:");
    let (mut geom, mut edges, mut present) = (Vec::new(), Vec::new(), BTreeSet::new());
    for (piece, edge) in resolved.geom.iter().zip(&resolved.edge_names) {
        // An edge is named by its two faces; the other one is the side the extrude made, or not.
        if let Some(curve) = edge.split('|').filter(|face| *face != now).find_map(|face| face.strip_prefix(&side)) {
            present.insert(curve.to_string());
            geom.push(piece.clone());
            edges.push(edge.clone());
        }
    }
    let (from, to) = loose_ends(&geom, tolerance)?;
    // The one curve of the cap's profile that no edge stands for: the line the two faces met in.
    let FeatureKind::Extrude { sketch, profiles, thin: None, .. } = &doc.feature(maker)?.kind else { return None };
    let drawn = st.sketch(sketch.0)?;
    let mut gone = BTreeSet::new();
    for index in crate::profile_selection_indices(drawn, profiles).ok()? {
        gone.extend(drawn.profiles.get(index)?.curve_ids().into_iter().filter(|curve| !present.contains(curve)));
    }
    let (Some(line), None) = (gone.pop_first(), gone.pop_first()) else { return None };
    let CurveKind::Line { a, b } = drawn.sketch.curves.iter().find(|curve| curve.id == line)?.kind else { return None };
    // The cap stands straight over its sketch, so on the cap the line runs where it was drawn.
    let place = |i: usize| Some(plane.to_world(plane.to_local(drawn.plane.to_world(drawn.sketch.point(i)?))));
    let (a, b) = (place(a)?, place(b)?);
    if [from, to].iter().any(|end| plane.to_world(*end).dist_to_segment(a, b) > tolerance) {
        return None;
    }
    geom.push(LinkGeom::Line(from, to));
    edges.push(String::new());
    Some((geom, edges))
}

/// The two ends at which the open chain `geom` stops, when it stops at exactly two.
fn loose_ends(geom: &[LinkGeom], tolerance: f64) -> Option<(Vec2, Vec2)> {
    let ends: Vec<Vec2> = geom
        .iter()
        .filter_map(|piece| match piece {
            LinkGeom::Line(a, b) | LinkGeom::Arc { a, b, .. } | LinkGeom::Conic { a, b, .. } => Some([*a, *b]),
            LinkGeom::Spline { pts, periodic: false, .. } => Some([*pts.first()?, *pts.last()?]),
            _ => None,
        })
        .flatten()
        .collect();
    let mut loose = ends.iter().enumerate().filter(|(i, p)| !ends.iter().enumerate().any(|(j, q)| j != *i && p.dist(*q) <= tolerance));
    let (Some((_, from)), Some((_, to)), None) = (loose.next(), loose.next(), loose.next()) else { return None };
    Some((*from, *to))
}
