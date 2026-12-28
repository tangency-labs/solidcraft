//! Placing the points of a weld-point file on a design's parts (#24180): each row of
//! [`crate::weld_import`] as the settings of one resistance spot weld, built once with the
//! builder the Weld command uses ([`crate::weld_follow::follow_weld`]), or the row's problem.
//! Nothing here changes a design: the importing command saves what comes back.
//!
//! A row's point lies on the outer face of its top sheet. Nothing is moved, merged, skipped or
//! guessed: a point that is on no face, on several, or on the place of another spot is the row's
//! error, and so is a sheet the file names that the spot's line does not meet.
//!
//! The record a row becomes is the one a face click with a fixed point makes: in `point`, the top
//! sheet's face and the point (with the row's id as its source); in `area`, a face of every sheet
//! below, nearest first. Every sheet below is written out, named by the file or found, so the
//! builder builds that whole stack or refuses: it never falls back to the nearest two sheets.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use crate::ModelBody;
use crate::weld::{MAX_WELDS, PickSource, WeldPick, WeldRecord, WeldSettings, source_taken};
use crate::weld_build::{STACK_REACH, TOUCH};
use crate::weld_follow::{WeldStatus, follow_weld};
use crate::weld_import::{PointRow, RowError, spot_settings};

/// How near two spots on the same sheets are the same spot, mm, unless the import says otherwise.
pub const DUPLICATE_DISTANCE: f64 = 0.05;
/// The largest duplicate distance an import may ask for, mm.
pub const MAX_DUPLICATE_DISTANCE: f64 = 1000.0;

/// An import's settings. None is saved with the design.
#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    /// Two spots on the same top sheet and sheets below, this near or nearer, are one spot twice.
    pub duplicate_distance: f64,
    /// The system the file's ids belong to ([`PickSource::system`]), given by the caller. Never
    /// taken from the file or its path.
    pub system: Option<String>,
}

impl Default for Options {
    fn default() -> Self {
        Self { duplicate_distance: DUPLICATE_DISTANCE, system: None }
    }
}

/// A row placed: the settings of its weld, built and with its picks named.
#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub row: usize,
    pub external_id: Option<String>,
    pub settings: WeldSettings,
}

/// The rows of a file, each placed or failed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Placement {
    pub placed: Vec<Placed>,
    pub failed: Vec<RowError>,
}

/// A spot where it is on the parts: its place, its top sheet and the sheets below, as parts.
struct Spot {
    at: [f64; 3],
    top: usize,
    below: Vec<usize>,
}

fn row_error(row: usize, field: Option<&str>, reason: impl Into<String>) -> RowError {
    RowError { row, field: field.map(str::to_string), reason: reason.into() }
}

/// Place every row of `rows` on `parts`, the design's bodies without its welds' beads, beside the
/// design's `welds`.
///
/// # Errors
/// The file as a whole is refused, before anything is built, when its rows would take the design
/// past its weld records, or when the options are out of range.
pub fn place(rows: &[PointRow], parts: &[&ModelBody], welds: &[WeldRecord], options: &Options) -> Result<Placement, RowError> {
    if !(options.duplicate_distance.is_finite() && (0.0..=MAX_DUPLICATE_DISTANCE).contains(&options.duplicate_distance)) {
        return Err(row_error(0, None, format!("`duplicate_distance` must be between 0 and {MAX_DUPLICATE_DISTANCE} mm")));
    }
    if let Some(system) = &options.system {
        PickSource { id: "x".into(), system: Some(system.clone()) }.validate().map_err(|why| row_error(0, None, format!("`system`: {why}")))?;
    }
    if welds.len().saturating_add(rows.len()) > MAX_WELDS {
        return Err(row_error(
            0,
            None,
            format!("the file has {} points and the design {} welds; a design holds at most {MAX_WELDS} welds", rows.len(), welds.len()),
        ));
    }
    let existing = existing_spots(welds, parts);
    let mut ids: BTreeMap<&str, usize> = BTreeMap::new();
    let mut earlier: Vec<(usize, Spot)> = Vec::new();
    let mut out = Placement::default();
    for row in rows {
        // The id is looked at first and whatever becomes of the row, so the same id twice is
        // reported even when the coordinates differ.
        let repeated = row.external_id.as_deref().and_then(|id| match ids.entry(id) {
            Entry::Occupied(first) => Some(*first.get()),
            Entry::Vacant(free) => {
                free.insert(row.row);
                None
            }
        });
        let result = match repeated {
            Some(first) => Err(row_error(row.row, Some("external_id"), format!("the id is also row {first}'s: an id is in a file once"))),
            None => one(row, parts, welds, options, &existing, &earlier),
        };
        match result {
            Ok((spot, settings)) => {
                earlier.push((row.row, spot));
                out.placed.push(Placed { row: row.row, external_id: row.external_id.clone(), settings });
            }
            Err(e) => out.failed.push(e),
        }
    }
    Ok(out)
}

/// One row: where it is, checked against the spots there are, then built.
fn one(
    row: &PointRow,
    parts: &[&ModelBody],
    welds: &[WeldRecord],
    options: &Options,
    existing: &[(u32, Spot)],
    earlier: &[(usize, Spot)],
) -> Result<(Spot, WeldSettings), RowError> {
    let (top, face) = top_sheet(row, parts)?;
    let below = sheets_below(row, top, face, parts)?;
    let spot = Spot { at: row.point, top, below: below.iter().map(|(part, _)| *part).collect() };
    let mut settings = spot_settings(row.point, row.diameter);
    let source = row.external_id.as_ref().map(|id| PickSource { id: id.clone(), system: options.system.clone() });
    let none = WeldPick { point: None, edge: None, face: None, body: None, index: None, name: None, from_edges: None, source: None };
    let on_top = WeldPick { face: Some(row.point), body: Some(parts[top].name.clone()), index: Some(face), ..none.clone() };
    settings.picks.insert("point".into(), vec![on_top, WeldPick { point: Some(row.point), source, ..none.clone() }]);
    if !below.is_empty() {
        let area = below
            .iter()
            .map(|(part, hit)| WeldPick { face: Some(hit.1), body: Some(parts[*part].name.clone()), index: Some(hit.0), ..none.clone() })
            .collect();
        settings.picks.insert("area".into(), area);
    }
    settings.validate().map_err(|why| row_error(row.row, None, why))?;
    if let Some((weld, source)) = source_taken(welds, &settings) {
        return Err(row_error(row.row, Some("external_id"), format!("the id {source} is already on a point of weld W{}", weld.number)));
    }
    let same = |other: &Spot| -> Result<bool, RowError> {
        if other.top != spot.top || other.below != spot.below {
            return Ok(false);
        }
        let apart = solidcraft_kernel::points::point_distance(spot.at, other.at).map_err(|e| row_error(row.row, None, e.to_string()))?;
        Ok(apart.value <= options.duplicate_distance)
    };
    for (number, other) in existing {
        if same(other)? {
            return Err(row_error(row.row, None, format!("weld W{number} already has a spot at this place, on the same sheets")));
        }
    }
    for (first, other) in earlier {
        if same(other)? {
            return Err(row_error(row.row, None, format!("row {first} has a spot at this place, on the same sheets")));
        }
    }
    let followed = follow_weld(&settings, parts);
    match followed.status {
        WeldStatus::Built => Ok((spot, followed.settings)),
        WeldStatus::NoLongerFits { why, .. }
        | WeldStatus::Lost(why)
        | WeldStatus::Ambiguous { why, .. }
        | WeldStatus::Failed(why)
        | WeldStatus::Suppressed(why) => Err(row_error(row.row, None, why)),
    }
}

/// The part named `name`: exactly one, and not a mesh body.
fn named_part(row: usize, field: &str, name: &str, parts: &[&ModelBody]) -> Result<usize, RowError> {
    let mut found = parts.iter().enumerate().filter(|(_, part)| part.name == name).map(|(i, _)| i);
    let (Some(part), None) = (found.next(), found.next()) else {
        let count = parts.iter().filter(|part| part.name == name).count();
        let why =
            if count == 0 { format!("no body is named `{name}`") } else { format!("{count} bodies are named `{name}`: the name must find one") };
        return Err(row_error(row, Some(field), why));
    };
    if parts[part].body.is_mesh() {
        return Err(row_error(row, Some(field), format!("`{name}` is a mesh body: a spot weld needs an exact body")));
    }
    Ok(part)
}

/// The faces of `part` the point lies on, within the builder's placement tolerance.
fn faces_at(row: usize, part: &ModelBody, at: [f64; 3]) -> Result<Vec<usize>, RowError> {
    let faces = part.body.faces_within(at.into(), TOUCH).map_err(|e| row_error(row, None, format!("`{}`: {e}", part.name)))?;
    Ok(faces.into_iter().map(|(face, _)| face).collect())
}

/// The one face of `part` the point lies on.
fn one_face(row: usize, field: Option<&str>, part: &ModelBody, faces: &[usize]) -> Result<usize, RowError> {
    match faces {
        [face] => Ok(*face),
        [] => {
            Err(row_error(row, field, format!("the point is not on `{}`: it must lie on the top sheet's outer face, within {TOUCH} mm", part.name)))
        }
        many => Err(row_error(
            row,
            field,
            format!("the point lies on {} faces of `{}` (an edge or a corner): a spot is on one face", many.len(), part.name),
        )),
    }
}

/// The row's top sheet and the face of it the point lies on: the body the file names, else the
/// one body the point is on. A point on two bodies needs `top_sheet`.
fn top_sheet(row: &PointRow, parts: &[&ModelBody]) -> Result<(usize, usize), RowError> {
    if let Some(name) = &row.top_sheet {
        let part = named_part(row.row, "top_sheet", name, parts)?;
        let faces = faces_at(row.row, parts[part], row.point)?;
        return Ok((part, one_face(row.row, Some("top_sheet"), parts[part], &faces)?));
    }
    let mut on: Vec<(usize, Vec<usize>)> = Vec::new();
    for (i, part) in parts.iter().enumerate().filter(|(_, part)| !part.body.is_mesh()) {
        let faces = faces_at(row.row, part, row.point)?;
        if !faces.is_empty() {
            on.push((i, faces));
        }
    }
    match &on[..] {
        [(part, faces)] => Ok((*part, one_face(row.row, None, parts[*part], faces)?)),
        [] => Err(row_error(row.row, None, format!("the point is on no body: it must lie on the top sheet's outer face, within {TOUCH} mm"))),
        many => {
            let names = many.iter().map(|(part, _)| format!("`{}`", parts[*part].name)).collect::<Vec<_>>().join(", ");
            Err(row_error(row.row, Some("top_sheet"), format!("the point is on {} bodies ({names}): name the top one in `top_sheet`", many.len())))
        }
    }
}

/// The first face of `part` the line from `at` along `inward` meets within the builder's reach:
/// the face, where it is met, and how far in.
fn first_met(part: &ModelBody, at: [f64; 3], inward: [f64; 3]) -> Result<Option<(usize, [f64; 3], f64)>, String> {
    met_within(part, at, inward, STACK_REACH)
}

/// How far below a point on `top` a sheet still is of its stack: the builder's reach, and under a sheet thicker than
/// that, as the builder takes it, one that lies nearer to it than it is thick.
fn reach(top: &ModelBody, at: [f64; 3], inward: [f64; 3]) -> Result<f64, String> {
    let hits = top.body.face_hits_by_ray(at, inward).map_err(|e| format!("`{}`: {e}", top.name))?;
    let thick = hits.iter().map(|hit| hit.distance).filter(|&d| d > TOUCH).min_by(f64::total_cmp);
    Ok(thick.map_or(STACK_REACH, |t| STACK_REACH.max(2.0 * t)))
}

/// [`first_met`], no farther in than `reach`.
fn met_within(part: &ModelBody, at: [f64; 3], inward: [f64; 3], reach: f64) -> Result<Option<(usize, [f64; 3], f64)>, String> {
    let hits = part.body.face_hits_by_ray(at, inward).map_err(|e| format!("`{}`: {e}", part.name))?;
    let nearest = hits.into_iter().min_by(|a, b| a.distance.total_cmp(&b.distance));
    Ok(nearest.filter(|hit| hit.distance <= reach).map(|hit| (hit.face, hit.point, hit.distance)))
}

/// The way into the stack at `at` on `face` of the top sheet: against the face's outward normal.
fn inward(top: &ModelBody, face: usize, at: [f64; 3]) -> Result<[f64; 3], String> {
    let out = top.body.face_normal_at(face, at.into()).map_err(|e| format!("`{}`: {e}", top.name))?;
    let out = out.ok_or_else(|| format!("`{}`: the face has no normal at the point", top.name))?;
    Ok([-out.x, -out.y, -out.z])
}

/// The sheets below the top sheet, nearest first, each with the face the spot's line meets first
/// and where: the bodies the file names, every one of which the line must meet, else every other
/// body the line meets within the builder's reach.
#[allow(clippy::type_complexity)]
fn sheets_below(row: &PointRow, top: usize, face: usize, parts: &[&ModelBody]) -> Result<Vec<(usize, (usize, [f64; 3]))>, RowError> {
    let inward = inward(parts[top], face, row.point).map_err(|why| row_error(row.row, None, why))?;
    let mut met: Vec<(f64, usize, (usize, [f64; 3]))> = Vec::new();
    if row.sheets.is_empty() {
        for (i, part) in parts.iter().enumerate().filter(|(i, part)| *i != top && !part.body.is_mesh()) {
            // (one met at the point itself lies on the other side, against the top sheet's inner face)
            if let Some((face, at, distance)) = first_met(part, row.point, inward).map_err(|why| row_error(row.row, None, why))?
                && distance > TOUCH
            {
                met.push((distance, i, (face, at)));
            }
        }
    }
    let reach = reach(parts[top], row.point, inward).map_err(|why| row_error(row.row, None, why))?;
    for name in &row.sheets {
        let part = named_part(row.row, "sheets", name, parts)?;
        if part == top {
            return Err(row_error(row.row, Some("sheets"), format!("`{name}` is the top sheet: `sheets` names the sheets below it")));
        }
        if met.iter().any(|(_, i, _)| *i == part) {
            return Err(row_error(row.row, Some("sheets"), format!("`{name}` is named twice")));
        }
        let hit = met_within(parts[part], row.point, inward, reach).map_err(|why| row_error(row.row, Some("sheets"), why))?;
        let Some((face, at, distance)) = hit else {
            return Err(row_error(
                row.row,
                Some("sheets"),
                format!("the spot's line does not meet `{name}` within {reach:.0} mm below the point: the sheet is not under this spot"),
            ));
        };
        met.push((distance, part, (face, at)));
    }
    met.sort_by(|a, b| a.0.total_cmp(&b.0));
    Ok(met.into_iter().map(|(_, part, hit)| (part, hit)).collect())
}

/// The design's spot welds where they are on `parts`, each point with its weld's number: what a
/// row is compared with. A weld whose sheets cannot be found on the parts any more is left out:
/// it has no place to compare.
fn existing_spots(welds: &[WeldRecord], parts: &[&ModelBody]) -> Vec<(u32, Spot)> {
    let mut out = Vec::new();
    for weld in welds.iter().filter(|weld| weld.settings.weld_type == "spot") {
        let group = |kind: &str| weld.settings.picks.get(kind).map_or(&[][..], Vec::as_slice);
        let part_of = |pick: &WeldPick| pick.body.as_deref().and_then(|name| parts.iter().position(|part| part.name == name));
        let fixed: Vec<[f64; 3]> = group("point").iter().filter_map(|pick| pick.point).collect();
        let on = |at: [f64; 3]| {
            parts.iter().position(|part| !part.body.is_mesh() && part.body.faces_within(at.into(), TOUCH).is_ok_and(|f| !f.is_empty()))
        };
        let clicked = group("point").iter().find(|pick| pick.point.is_none());
        let Some(top) = clicked.and_then(part_of).or_else(|| fixed.first().and_then(|at| on(*at))) else { continue };
        let places: Vec<[f64; 3]> = if fixed.is_empty() {
            group("point").iter().filter(|pick| part_of(pick) == Some(top)).filter_map(|pick| pick.face).collect()
        } else {
            fixed
        };
        let mut named: Vec<usize> = Vec::new();
        for part in group("point").iter().chain(group("area")).filter_map(part_of) {
            if part != top && !named.contains(&part) {
                named.push(part);
            }
        }
        for at in places {
            let below = if named.is_empty() { found_below(top, at, parts) } else { Some(named.clone()) };
            if let Some(below) = below {
                out.push((weld.number, Spot { at, top, below }));
            }
        }
    }
    out
}

/// The sheets the builder finds under a spot at `at` on `top` when its weld names none.
fn found_below(top: usize, at: [f64; 3], parts: &[&ModelBody]) -> Option<Vec<usize>> {
    let face = parts[top].body.face_within(at.into(), TOUCH).ok().flatten()?;
    let inward = inward(parts[top], face, at).ok()?;
    let mut met: Vec<(f64, usize)> = Vec::new();
    let reach = reach(parts[top], at, inward).ok()?;
    for (i, part) in parts.iter().enumerate().filter(|(i, part)| *i != top && !part.body.is_mesh()) {
        if let Some((_, _, distance)) = met_within(part, at, inward, reach).ok()? {
            met.push((distance, i));
        }
    }
    met.sort_by(|a, b| a.0.total_cmp(&b.0));
    // (past the reach the builder takes the nearest alone, and only where none lies within it)
    if let Some((nearest, _)) = met.first() {
        if *nearest > STACK_REACH {
            met.truncate(1);
        } else {
            met.retain(|(distance, _)| *distance <= STACK_REACH);
        }
    }
    Some(met.into_iter().map(|(_, part)| part).collect())
}

#[cfg(test)]
#[path = "weld_import_place_tests.rs"]
mod tests;
