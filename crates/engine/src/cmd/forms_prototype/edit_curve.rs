//! Edit by Curve: a chain of Form edges takes the shape of one smooth curve through a few
//! handles, so a sheer line or a canopy outline is faired by moving three or four handles and
//! not every cage point along it.
//!
//! The selected edges are strung into one chain, open or closed. The kernel fits the curve to
//! the chain's points (control points, or the points of the evaluated Form) or takes the handles
//! as given, and tells where each chain point goes: by as much as the curve has moved, since it
//! was fitted, at the place along it that the point has along the chain, or on request onto the
//! curve there. The points go through the same edits a drag uses, so frozen points and the fixed
//! rim of a Form Surface stay, symmetry partners follow, and surface points are solved for. The
//! whole move is one undoable edit.
//!
//! What stays of a frozen point is what Freeze holds in every edit: its control point. The
//! surface there follows the controls moved beside it, with surface points carried too: its own
//! control is frozen, so holding its place on the surface as well would leave the solve nothing
//! to hold it with but the chain's other points, taken off their curve.
//!
//! A chain that the Form's symmetry takes onto itself (a ring across the mirror plane) has
//! handles that are images of each other, so its curve is its own image and its points go
//! where the curve says. One that holds partners of its points without being its own image is
//! refused.
use super::{edit_with_derived_fit, form, params, parse};
use crate::forms_prototype::Form;
use crate::{EngineError, Result, Session};
use serde_json::Value;
use solidcraft_feature_forms::chain_curve::{Chain, chain_image, chain_of, default_handles, fitted, through};
use solidcraft_kernel::api::Vec3;
use std::collections::BTreeSet;

/// A chain has moved when one of its points ends farther than this (mm) from where it was.
pub(super) const MOVED: f64 = 1e-9;

/// How many points an edit of `ids` places: these and their symmetry partners, each once.
fn with_partners(form: &Form, ids: &[usize]) -> usize {
    let Some(symmetry) = &form.symmetry else { return ids.len() };
    ids.iter().flat_map(|&id| symmetry.orbit(id).unwrap_or_else(|_| vec![id])).collect::<BTreeSet<_>>().len()
}

pub(super) fn refused(error: solidcraft_feature_forms::SubdivisionError) -> EngineError {
    EngineError::Other(error.to_string())
}

/// The chain that `edges` string together, where the Form's symmetry takes its points
/// ([`chain_image`]), and where they are: on the evaluated Form (`surface`) or as control points.
pub(super) fn chain_points(form: &Form, edges: &[[usize; 2]], surface: bool) -> Result<(Chain, Vec<usize>, Vec<Vec3>)> {
    let chain = chain_of(&form.logical.faces, edges).map_err(refused)?;
    // The two points of a trim wall's upper rim come after the Form's own. They are no points of
    // the evaluated Form, and they move only together, by one translation.
    if chain.points.iter().any(|&id| id >= form.cage.points.len()) {
        return Err(EngineError::Other(
            "the chain runs along the rim of a trim wall, which moves only as a whole: select edges of the Form itself".into(),
        ));
    }
    let image = chain_image(&chain, form.symmetry.as_ref()).map_err(refused)?;
    // The Form's own points come first in both.
    let source = if surface { form.surface.vertices.clone() } else { form.control_positions() };
    let points = chain
        .points
        .iter()
        .map(|&id| source.get(id).copied().filter(|_| form.selectable_control(id)))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| EngineError::Other("the chain has a point that cannot be edited".into()))?;
    Ok((chain, image, points))
}

/// The points of the chain that stay where they are: frozen ones and the fixed rim of a Form
/// Surface.
pub(super) fn held_points(form: &Form, chain: &Chain) -> Vec<usize> {
    let fixed = form.profile.as_ref().map(|profile| profile.boundary()).unwrap_or_default();
    chain.points.iter().copied().filter(|id| form.frozen.contains(id) || fixed.contains(id)).collect()
}

/// Move the points `ids` of a chain to `positions` in one undoable edit.
pub(super) fn place(form: &mut Form, tolerance: Option<f64>, ids: &[usize], positions: &[Vec3], surface: bool) -> Result<()> {
    // Surface points, and all points of a refined Form, are solved for, and that edit limits
    // how many points it takes, the symmetry partners among them.
    let solved = surface || form.hierarchy.is_some();
    let placed = with_partners(form, ids);
    let count = if placed > ids.len() {
        format!("the chain has {} points to move, {placed} with their symmetry partners", ids.len())
    } else {
        format!("the chain has {} points to move", ids.len())
    };
    let positions: Vec<[f64; 3]> = positions.iter().map(|to| [to.x, to.y, to.z]).collect();
    edit_with_derived_fit(form, tolerance, |form| if surface { form.set_surface(ids, &positions, true) } else { form.set(ids, &positions, true) })
        .map_err(|e| if solved { EngineError::Other(format!("{e}; {count}")) } else { e })
}

pub(super) fn edit_curve(s: &mut Session, p: &Value) -> Result<Value> {
    let args: params::EditCurve = parse(p)?;
    let tolerance = crate::forms_prototype::derived_edit_tolerance(s)?;
    let form = form(s)?;
    let surface = matches!(args.points, params::ProjectionPoints::Surface);
    let (chain, image, points) = chain_points(form, &args.edges, surface)?;
    let given: Option<Vec<_>> = args.positions.as_ref().map(|positions| positions.iter().map(|&[x, y, z]| Vec3::new(x, y, z)).collect());
    let count = match (&given, args.handles) {
        (Some(given), Some(count)) if count != given.len() => {
            return Err(EngineError::Other(format!("give one position for each of the {count} handles, or leave handles out")));
        }
        (Some(given), _) => given.len(),
        (None, count) => count.unwrap_or_else(|| default_handles(points.len(), chain.closed, &image)),
    };
    // The curve the chain lies along as it is, and the curve asked for. The handles of both have
    // the symmetry of the points they sit at: on the plane with a point on it, and images of each
    // other at partners, so that the points of a chain that is its own image go where the curve
    // says and need no pulling back to their partners.
    let fit = fitted(&points, chain.closed, count, &image).map_err(refused)?;
    let at: Vec<usize> = fit.stations.iter().filter_map(|&station| chain.points.get(station).copied()).collect();
    let rest = form.symmetric_places(&at, &fit.handles, None)?;
    let handles = match &given {
        Some(given) => form.symmetric_places(&at, given, None)?,
        None => rest.clone(),
    };
    let curve = through(&points, chain.closed, &image, &rest, &handles, args.on_curve).map_err(refused)?;
    let held = held_points(form, &chain);
    let free = || chain.points.iter().zip(&curve.points).zip(&curve.moves).filter(|((id, _), _)| !held.contains(id));
    if held.len() == chain.points.len() {
        return Err(EngineError::Other(
            "every point of the chain is held: frozen points and the rim of a Form Surface stay where they are; unfreeze points to edit them".into(),
        ));
    }
    // A chain that its curve does not move (the fitted curve, or a curve its points are on
    // already) stays as it is, without an undo step: the curve is still told, for its handles.
    if free().any(|(_, moved)| *moved > MOVED) {
        let (ids, positions): (Vec<usize>, Vec<Vec3>) = free().map(|((&id, &to), _)| (id, to)).unzip();
        place(form, tolerance, &ids, &positions, surface)?;
    }
    let told = params::EditCurveReply {
        vertices: chain.points,
        closed: chain.closed,
        handles: curve.handles.iter().map(|p| [p.x, p.y, p.z]).collect(),
        stations: curve.stations,
        curve: curve.curve.iter().map(|p| [p.x, p.y, p.z]).collect(),
        held,
    };
    let mut reply = form.inspect();
    reply["edit_curve"] = serde_json::to_value(told).map_err(|e| EngineError::Other(format!("Edit by Curve could not tell its curve: {e}")))?;
    Ok(reply)
}
