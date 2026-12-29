//! Deform: the whole Form, or its given points, turned about an axis by more the farther along it
//! they lie (Twist).
//!
//! The kernel maps each point. The points then go through the same edits a drag uses, as one
//! undoable step: control points as they are, surface points and all points of a refined Form by a
//! solve. That solve also holds the points before the stretch, which the ones that move would
//! else carry along.
//!
//! The point that moves leads and its symmetry partners follow, so a twist of a mirrored wing from
//! the middle to one tip turns both tips. Where two partners would move to places that are no images
//! of each other the edit would take their mean, which flattens a twist without a word: that is
//! refused instead.
use super::{edit_with_derived_fit, form, params, parse, shown_axis};
use crate::forms_prototype::Form;
use crate::schema::types::AxisLine;
use crate::{EngineError, Result, Session};
use cad_geom::cage_deform::{AxisStretch, stretch_along};
use cad_geom::cage_symmetry::{Torn, with_images};
use cad_geom::symmetry::SymmetryMap;
use cad_geom::vec_geom::EPS;
use serde_json::{Value, json};
use solidcraft_feature_forms::symmetry::PARTNER_TOLERANCE;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::Vec3;
use std::collections::BTreeMap;

const CMD: &str = "form.prototype.deform";

fn refused(why: impl std::fmt::Display) -> EngineError {
    EngineError::Other(why.to_string())
}

/// The Form's own points in its frame, those of its surface or its control points. The two points of
/// a trim wall's rim, which the Form derives, come after them and are left out.
fn own_points(form: &Form, surface: bool) -> Vec<Vec3> {
    let shown = if surface { form.surface.vertices.clone() } else { form.control_positions() };
    shown.iter().take(form.cage.points.len()).map(|&p| form.placement.local_point(p)).collect()
}

/// Where Deform begins and ends when it is not told, in mm along the axis from its origin: at the
/// ends of `vertices` (every point when empty), of the surface points or of the control points.
/// While a tool previews, those of the Form the tool started from.
pub fn deform_stretch(s: &Session, axis: Option<usize>, line: Option<&Value>, vertices: &[usize], surface: bool) -> Result<[f64; 2]> {
    let line = line.map(|line| AxisLine(line.clone()));
    let (origin, direction) = shown_axis(s, axis, line.as_ref(), CMD)?;
    let form = s.forms_prototype.as_deref().ok_or_else(|| refused("create a Form first"))?;
    stretch_of(form.tool_original.as_deref().unwrap_or(form), vertices, origin, direction, surface)
}
fn stretch_of(form: &Form, vertices: &[usize], origin: Vec3, direction: Vec3, surface: bool) -> Result<[f64; 2]> {
    let map = form.symmetry.as_ref().map(|symmetry| symmetry.map()).transpose().map_err(refused)?;
    let mirror = map.as_ref().and_then(|map| if let SymmetryMap::Mirror(plane) = map { Some(plane) } else { None });
    let (origin, direction) = (form.placement.local_point(origin), form.placement.local_vector(direction));
    let points = own_points(form, surface);
    let along = |vertices: &[usize]| {
        let points: Vec<Vec3> = form.editable_points(vertices)?.into_iter().filter_map(|id| points.get(id).copied()).collect();
        stretch_along(&points, origin, direction, mirror).ok_or_else(|| refused("the axis needs a finite origin and a direction"))
    };
    let [from, to] = along(vertices)?;
    if (to - from).abs() > EPS || vertices.is_empty() {
        return Ok([from, to]);
    }
    // One row across the axis, as at a wing's tip, takes its part of the whole Form's stretch: on
    // the lower side of a mirror that of the other side, mirrored. At the end where the stretch
    // begins it would take nothing, so there the stretch runs towards it.
    let [start, end] = along(&[])?;
    Ok(if from < start - EPS {
        [start, 2.0 * start - end]
    } else if from <= start + EPS {
        [end, start]
    } else {
        [start, end]
    })
}

pub(super) fn deform(s: &mut Session, p: &Value) -> Result<Value> {
    let args: params::Deform = parse(p)?;
    let (origin, direction) = shown_axis(s, args.axis, args.line.as_ref(), CMD)?;
    let tolerance = crate::forms_prototype::derived_edit_tolerance(s)?;
    let form = form(s)?;
    if form.matching.is_some() {
        return Err(refused("detach Match before Deform"));
    }
    let surface = matches!(args.points, params::ProjectionPoints::Surface);
    let [start, end] = match (args.from, args.to) {
        (Some(from), Some(to)) => [from, to],
        _ => stretch_of(form, &args.vertices, origin, direction, surface)?,
    };
    let (from, to) = (args.from.unwrap_or(start), args.to.unwrap_or(end));
    let stretch = AxisStretch::new(form.placement.local_point(origin), form.placement.local_vector(direction), from, to)
        .ok_or_else(|| refused("From and To are the same place on the axis: give two different places"))?;
    let angle = args.angle.to_radians();
    let map = |p: Vec3| match args.kind {
        params::DeformType::Twist => stretch.twisted(p, angle),
    };

    let rim = form.profile.as_ref().map(|profile| profile.boundary()).unwrap_or_default();
    let mut ids = form.editable_points(&args.vertices)?;
    ids.retain(|id| !rim.contains(id));
    // Frozen points stay. Left in, a deformation that moves every point by one map would place the
    // whole Form with them.
    let given = ids.len();
    ids.retain(|id| !form.frozen.contains(id));
    let held = given - ids.len();

    let points = own_points(form, surface);
    let mut places: BTreeMap<usize, Vec3> = ids.iter().filter_map(|&id| Some((id, map(*points.get(id)?)))).collect();
    if let Some(symmetry) = &form.symmetry {
        symmetry.validate(&form.cage).map_err(refused)?;
        let map = symmetry.map().map_err(refused)?;
        places = with_images(&points, &symmetry.partners, &map, &places, PARTNER_TOLERANCE).map_err(|torn| {
            let what = match torn {
                Torn::Copies => "a point and its partner would move to places that do not match",
                Torn::Fixed => "a point on the mirror plane or axis would leave it",
            };
            refused(format!("this breaks the Form's symmetry: {what}. Choose another axis or range, or turn symmetry off"))
        })?;
    }
    let moves = |id: &usize, to: &Vec3| points.get(*id).is_some_and(|from| from.dist(*to) > EPS);
    let moved = places.iter().filter(|(id, to)| moves(id, to)).count();
    if moved == 0 {
        return Err(refused(
            "nothing moves: the angle is 0 or a whole number of turns, or the points lie before From or on the axis, or are held; frozen points and the rim of a Form Surface always stay",
        ));
    }
    // Surface points, and all points of a refined Form, are solved for, and that edit limits how
    // many points it takes. The points that stay are held by it.
    let solved = surface || form.hierarchy.is_some();
    if !solved {
        places.retain(|id, to| moves(id, to));
    }
    let (ids, positions): (Vec<usize>, Vec<_>) = places.into_iter().map(|(id, p)| (id, <[f64; 3]>::from(form.placement.point(p)))).unzip();
    edit_with_derived_fit(form, tolerance, |form| if surface { form.set_surface(&ids, &positions, true) } else { form.set(&ids, &positions, true) })
        .map_err(|e| if solved { refused(format!("{e}; {moved} points would move and {} would be held", ids.len() - moved)) } else { e })?;
    let mut reply = form.inspect();
    reply["deform"] = json!(params::DeformReply { from, to, moved, held });
    Ok(reply)
}
