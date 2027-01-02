//! Deform: the whole Form, or its given points, changed along an axis, by more the farther along it
//! they lie: turned about it (Twist), bent with it into an arc (Bend) or scaled toward it (Taper).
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
use super::edit_curve::with_partners;
use super::{edit_with_derived_fit, form, params, parse, shown_axis};
use crate::forms_prototype::Form;
use crate::params::bad;
use crate::schema::types::AxisLine;
use crate::{EngineError, Result, Session};
use cad_geom::cage_deform::{AxisStretch, largest_turn, stretch_along};
use cad_geom::cage_symmetry::{Torn, with_images};
use cad_geom::symmetry::SymmetryMap;
use cad_geom::vec_geom::EPS;
use serde_json::{Value, json};
use solidcraft_feature_forms::symmetry::PARTNER_TOLERANCE;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::Vec3;
use std::collections::{BTreeMap, BTreeSet};

const CMD: &str = "form.prototype.deform";
/// The degrees one edge may not turn by: there a box keeps only about half of its volume.
const COLLAPSED: f64 = 90.0;
/// The degrees one edge may turn by without a word: there a box still keeps 98 % of its volume.
const EVEN: f64 = 15.0;
/// The largest twist in degrees: a larger angle says nothing about where the points end.
const MOST: f64 = 1e9;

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
    let form = s.forms_prototype.as_deref().ok_or_else(|| refused("create a Form first"))?.before_tool();
    let (origin, direction) = match (axis, line) {
        // Not as previewed: a preview that turns the whole Form turns its axes too.
        (Some(axis), None) => form.own_axis(axis)?,
        _ => shown_axis(s, axis, line.map(|line| AxisLine(line.clone())).as_ref(), CMD)?,
    };
    stretch_of(form, vertices, origin, direction, surface)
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
    // begins it would take nothing, so there the stretch runs toward it.
    let [start, end] = along(&[])?;
    Ok(if from < start - EPS {
        [start, 2.0 * start - end]
    } else if from <= start + EPS {
        [end, start]
    } else {
        [start, end]
    })
}

/// Where a point of the Form goes, in the Form's frame.
type Map = Box<dyn Fn(Vec3) -> Vec3>;
/// The degrees of a twist, or those of a bend and the side it bends to.
type Turn = (f64, Option<Vec3>);

/// What one edge of the Form takes of a `turn` of the points `ids`: the degrees it turns by, and for an
/// even shape the rows of faces the change needs, where it has fewer. The `edges` are
/// those of the control points, also where surface points lead: the control points follow them.
/// Refused where an edge would collapse, or where a bend would fold the Form. The refusal names an
/// angle that is accepted, or says why even that one is not: `keeps` refuses it.
fn turn_per_edge(
    form: &Form,
    edges: &[[usize; 2]],
    stretch: AxisStretch,
    ids: &BTreeSet<usize>,
    (degrees, side): Turn,
    keeps: impl Fn(f64) -> Result<()>,
) -> Result<(f64, Option<usize>)> {
    let map = form.symmetry.as_ref().map(|symmetry| symmetry.map()).transpose().map_err(refused)?;
    let symmetry = form.symmetry.as_ref().zip(map.as_ref()).map(|(symmetry, map)| (symmetry.partners.as_slice(), map));
    let edges = stretch.turning_edges(&form.cage.points, edges.iter().copied(), ids, side, symmetry);
    let part = largest_turn(&edges);
    let turn = degrees.abs() * part;
    // Never one: an edge across a mirror plane, which turns from both ends, needs more also below 15.
    let rows = ((degrees.abs() / EVEN - EPS).ceil() as usize).max(2);
    let folded = |degrees: f64| side.is_some_and(|side| stretch.folded(&edges, map.as_ref(), side, degrees.to_radians()));
    let fitting = |mut limit: f64| -> Result<String> {
        loop {
            // Down to the next 0.1 degrees below the first angle that does not fit, which may come out a hair high.
            let fits = ((limit * 10.0 - EPS).ceil() - 1.0) / 10.0;
            if fits <= 0.0 {
                return Ok(String::new());
            }
            if !folded(fits * degrees.signum()) {
                let fits = fits * degrees.signum();
                // Half a turn may keep a symmetry that no smaller angle does.
                keeps(fits)?;
                return Ok(format!(" An angle of {fits} degrees is accepted."));
            }
            // Halve down to where the fold begins.
            let mut fine = 0.0;
            limit = fits;
            for _ in 0..30 {
                let half = (fine + limit) / 2.0;
                *(if folded(half * degrees.signum()) { &mut limit } else { &mut fine }) = half;
            }
        }
    };
    if turn >= COLLAPSED - EPS {
        return Err(refused(format!(
            "one edge would turn by {} degrees; from {COLLAPSED} on the Form collapses.{} The whole angle needs at least {rows} equally long rows of faces between From and To, all moving (Insert Edge).",
            (turn * 10.0).round() / 10.0,
            fitting(COLLAPSED / part)?
        )));
    }
    if folded(degrees) {
        return Err(refused(format!(
            "the Form would fold: at {} degrees an edge would run backwards.{} A longer range, another direction or moving the points beside it too may help",
            // An angle from the panel has been radians.
            (degrees * 1e6).round() / 1e6,
            fitting(degrees.abs())?
        )));
    }
    Ok((turn, (turn > EVEN + EPS).then_some(rows)))
}

/// The change `args` ask for along `stretch`, by `degrees`, and how it turns the points; Taper does not.
fn change(args: &params::Deform, stretch: AxisStretch, degrees: f64) -> Result<(Map, Option<Turn>)> {
    use params::DeformType::{Bend, Taper, Twist};
    let (kind, takes): (_, &[&str]) = match args.kind {
        Twist => ("twist", &["angle"]),
        Bend => ("bend", &["angle", "direction"]),
        Taper => ("taper", &["scale"]),
    };
    let given = [("angle", args.angle.is_some()), ("scale", args.scale.is_some()), ("direction", args.direction.is_some())];
    if let Some((name, _)) = given.iter().find(|(name, given)| *given && !takes.contains(name)) {
        return Err(bad(CMD, format!("`{name}` does not go with `type` {kind}")));
    }
    let angle = degrees.to_radians();
    Ok(match args.kind {
        Twist => {
            if degrees.abs() > MOST {
                return Err(bad(CMD, format!("Twist takes at most {MOST} degrees either way")));
            }
            (Box::new(move |p| stretch.twisted(p, angle)), Some((degrees, None)))
        }
        Bend => {
            let own = args.direction.and_then(|axis| [Vec3::X, Vec3::Y, Vec3::Z].get(axis).copied());
            let own = own.ok_or_else(|| bad(CMD, "Bend needs `direction`: 0, 1 or 2 for the Form's X, Y or Z axis"))?;
            let side = stretch.side(own).ok_or_else(|| bad(CMD, "Direction lies along the axis: bend toward another one"))?;
            if degrees.abs() > 360.0 {
                return Err(bad(CMD, "Bend takes at most 360 degrees either way: past a whole turn the Form would run into itself"));
            }
            (Box::new(move |p| stretch.bent(p, side, angle)), Some((degrees, Some(side))))
        }
        Taper => {
            let scale = args.scale.unwrap_or(1.0);
            if scale <= 0.0 {
                return Err(bad(CMD, "Scale must be above 0"));
            }
            (Box::new(move |p| stretch.tapered(p, scale)), None)
        }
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

    let rim = form.profile.as_ref().map(|profile| profile.boundary()).unwrap_or_default();
    let mut ids = form.editable_points(&args.vertices)?;
    ids.retain(|id| !rim.contains(id));
    // Frozen points stay. Left in, a deformation that moves every point by one map would place the
    // whole Form with them.
    let given = ids.len();
    ids.retain(|id| !form.frozen.contains(id));
    let held = given - ids.len();

    let points = own_points(form, surface);
    // Where the change by `degrees` takes the points, and with symmetry their partners.
    let placed = |degrees: f64| {
        let (map, turn) = change(&args, stretch, degrees)?;
        let places: BTreeMap<usize, Vec3> = ids.iter().filter_map(|&id| Some((id, map(*points.get(id)?)))).collect();
        let Some(symmetry) = &form.symmetry else { return Ok((places, turn)) };
        symmetry.validate(&form.cage).map_err(refused)?;
        let map = symmetry.map().map_err(refused)?;
        let places = with_images(&points, &symmetry.partners, &map, &places, PARTNER_TOLERANCE).map_err(|torn| {
            let what = match torn {
                Torn::Copies => "a point and its partner would move to places that do not match",
                Torn::Fixed => "a point on the mirror plane or axis would leave it",
            };
            let other = if matches!(args.kind, params::DeformType::Bend) { "axis, direction or range" } else { "axis or range" };
            refused(format!("this breaks the Form's symmetry: {what}. Choose another {other}, or turn symmetry off"))
        })?;
        Ok((places, turn))
    };
    let (mut places, turn) = placed(args.angle.unwrap_or(0.0))?;
    let moves = |id: &usize, to: &Vec3| points.get(*id).is_some_and(|from| from.dist(*to) > EPS);
    let moved = places.iter().filter(|(id, to)| moves(id, to)).count();
    if moved == 0 {
        let still = match args.kind {
            params::DeformType::Twist if args.angle.unwrap_or(0.0) % 360.0 == 0.0 => "the angle is 0 or a whole number of turns",
            params::DeformType::Bend if args.angle.unwrap_or(0.0) == 0.0 => "the angle is 0",
            params::DeformType::Taper if args.scale.unwrap_or(1.0) == 1.0 => "the scale is 1",
            _ if places.is_empty() => "frozen points and the rim of a Form Surface or a trim wall stay",
            _ => "the points lie before From or on the axis, or the change is too small",
        };
        return Err(refused(format!("nothing moves: {still}")));
    }
    // On a refined Form the visible edges.
    let edges: Vec<_> = form.surface.boundaries.iter().map(|(edge, _)| *edge).collect();
    let (edge_turn, rows) =
        turn.map_or(Ok((0.0, None)), |turn| turn_per_edge(form, &edges, stretch, &ids, turn, |degrees| placed(degrees).map(drop)))?;
    // A partner goes along where the change reaches its point, also one on the axis, which stays.
    let reached = ids.iter().filter(|&&id| points.get(id).is_some_and(|p| stretch.share(*p) > EPS));
    let (before, edited) = (form.cage.points.clone(), &with_partners(form, reached) | &ids);
    // Surface points, but for those of a Form Surface, and all points of a refined Form are solved
    // for, and that edit limits how many points it takes. The points that stay are held by it.
    let solved = (surface && form.profile.is_none()) || form.hierarchy.is_some();
    if !solved {
        places.retain(|id, to| moves(id, to));
    }
    let (ids, positions): (Vec<usize>, Vec<_>) = places.into_iter().map(|(id, p)| (id, <[f64; 3]>::from(form.placement.point(p)))).unzip();
    edit_with_derived_fit(form, tolerance, |form| if surface { form.set_surface(&ids, &positions, true) } else { form.set(&ids, &positions, true) })
        .map_err(|e| {
            if !solved {
                return e;
            }
            // A refined Form is solved for either way.
            let out = if form.hierarchy.is_none() { ". Control points need no solve: turn Move control points on (`points`: control)" } else { "" };
            refused(format!("{e}; {moved} points would move and {} would be held{out}", ids.len() - moved))
        })?;
    // The control points shape the surface, also where surface points lead: those can pass as well.
    let mut passing_held = stretch.passing_held(&before, &edges, &edited, &form.cage.points);
    if surface {
        passing_held = passing_held.max(stretch.passing_held(&points, &edges, &edited, &own_points(form, true)));
    }
    let mut reply = form.inspect();
    reply["deform"] = json!(params::DeformReply { from, to, moved, held, edge_turn, rows, passing_held });
    Ok(reply)
}
