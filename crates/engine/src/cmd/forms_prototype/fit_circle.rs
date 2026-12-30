//! Fit to circle: a closed ring of Form edges becomes round, with a diameter that can be given:
//! the rim of a hole, a border inside a flat place, a ring around a tube.
//!
//! The selected edges are strung into one ring as Edit by Curve does it, and the kernel tells the
//! circle and where each point goes: at even steps, with the least way. The points are those of
//! the evaluated Form, so the diameter is one that can be measured on the surface, or on request
//! the control points. They go through the same edits a drag uses, so symmetry partners follow and
//! surface points are solved for. The whole move is one undoable edit.
//!
//! The ring comes out round or not at all: one with a point that would stay behind (a frozen
//! point, the fixed rim of a Form Surface, a point that symmetry holds on its plane) is refused.
use super::edit_curve::{MOVED, chain_points, held_points, place, refused};
use super::{form, params, parse};
use crate::forms_prototype::Form;
use crate::{EngineError, Result, Session};
use serde_json::Value;
use solidcraft_feature_forms::chain_curve::{RingCircle, off_circle, ring_circle};
use solidcraft_geom::prelude::*;
use std::collections::BTreeSet;

/// Symmetry leaves the circle alone when it takes no point of it farther away than this share of
/// its diameter. Partners may differ by a rounding, which grows with the circle.
const ROUND: f64 = 1e-6;

pub(super) fn fit_circle(s: &mut Session, p: &Value) -> Result<Value> {
    let args: params::FitCircle = parse(p)?;
    let tolerance = crate::forms_prototype::derived_edit_tolerance(s)?;
    let form = form(s)?;
    if form.edit_face.is_some() {
        return Err(EngineError::Other(
            "Fit to circle rounds the surface of a Form; Edit Face moves the face's own control net: move its points, or Cancel".into(),
        ));
    }
    // Match puts its rim back on the support after an edit, off the circle.
    if form.matching.is_some() {
        return Err(EngineError::Other("detach Match before Fit to circle".into()));
    }
    let surface = matches!(args.points, params::ProjectionPoints::Surface);
    let (chain, _, points) = chain_points(form, &args.edges, surface)?;
    if !chain.closed {
        return Err(EngineError::Other("the selected edges are an open chain: select the edges of a closed loop".into()));
    }
    let held = held_points(form, &chain).len();
    if held > 0 {
        return Err(EngineError::Other(format!(
            "points of the loop that stay where they are: {held}. Frozen points and the rim of a Form Surface do not move, and without them the loop cannot become a circle"
        )));
    }
    let circle = ring_circle(&points, args.diameter).map_err(refused)?;
    let places = form.symmetric_places(&chain.points, &circle.points, None)?;
    if places.iter().zip(&circle.points).any(|(place, to)| place.dist(*to) > ROUND * circle.diameter.max(1.0)) {
        return Err(EngineError::Other(
            "symmetry holds a point of the loop on its plane or axis, so the loop cannot become a circle: turn symmetry off for this step, or select a loop that symmetry takes onto itself or that lies on one side".into(),
        ));
    }
    // A ring that lies on its circle already stays as it is, without an undo step.
    if points.iter().zip(&places).any(|(from, to)| from.dist(*to) > MOVED) {
        place(form, tolerance, &chain.points, &places, surface)?;
    }
    let deviation = if surface { deviation(form, &args.edges, &circle) } else { None };
    let told = params::FitCircleReply {
        vertices: chain.points,
        diameter: circle.diameter,
        center: [circle.center.x, circle.center.y, circle.center.z],
        normal: [circle.normal.x, circle.normal.y, circle.normal.z],
        deviation,
    };
    let mut reply = form.inspect();
    reply["fit_circle"] = serde_json::to_value(told).map_err(|e| EngineError::Other(format!("Fit to circle could not tell its circle: {e}")))?;
    Ok(reply)
}

/// How far the surface is off the circle along the ring (mm): between its points it bends by its
/// own rule. It is measured on the surface as it is displayed, where that has at least three
/// places between the ends of every edge of the ring. None where it has fewer, which would say
/// too little or nothing: at a Preview detail of 0 or 1, and on a Form Surface, whose edges are
/// drawn straight.
fn deviation(form: &Form, edges: &[[usize; 2]], circle: &RingCircle) -> Option<f64> {
    let sorted = |[a, b]: [usize; 2]| [a.min(b), a.max(b)];
    let ring: BTreeSet<[usize; 2]> = edges.iter().copied().map(sorted).collect();
    let curves = form.surface.boundaries.iter().filter(|(edge, _)| ring.contains(&sorted(*edge)));
    curves
        .map(|(_, curve)| (curve.len() >= 5).then(|| off_circle(circle.center, circle.normal, circle.diameter, curve)))
        .try_fold(0.0, |farthest: f64, off| Some(farthest.max(off?)))
}
