//! Welds compared with what documents cover (#24180 W72): `weld.procedure.check` and
//! `weld.library.check`. Read only; nothing is compared, or built, where there is no document.
use super::weld::named_welds;
use super::weld_procedure::reply;
use crate::params::bad;
use crate::schema::weld_cover::{WeldAgainstProcedures, WeldCoverCheckParams, WeldCoverChecked, WeldCoverPoint, WeldProcedureFit};
use crate::{Result, Session};
use serde_json::Value;
use solidcraft_doc::weld::WeldSettings;
use solidcraft_doc::weld_cover::{Part, Point, worst};
use solidcraft_doc::weld_follow::follow_picks;
use solidcraft_doc::weld_procedure::WeldProcedure;
use solidcraft_doc::{DEFAULT_MATERIAL, Document, ModelState};
use std::collections::BTreeMap;

/// The most comparisons one reply holds.
const MAX_COMPARED: usize = 10_000;

/// A weld as it is compared.
pub(super) struct Known {
    pub(super) id: u64,
    pub(super) name: String,
    pub(super) settings: WeldSettings,
    /// The parts it joins: the ones picked and the ones its beads touch.
    pub(super) parts: Vec<Part>,
}

/// The part `name` of `doc` as it stands in `world`, measured; known by its name alone where it is not there.
pub(super) fn part_of(doc: &Document, world: Option<&ModelState>, name: &str) -> Part {
    let Some(body) = world.and_then(|world| world.body(name)) else { return Part { name: name.to_owned(), ..Default::default() } };
    let material = doc.resolved_body_material(body.definition_name()).filter(|material| *material != DEFAULT_MATERIAL);
    Part::of(name, &body.body, material)
}

/// The welds `ids`, or every weld, to be compared with `documents` documents each; none where there
/// is no document.
pub(super) fn known(s: &Session, cmd: &str, ids: Option<Vec<u64>>, documents: usize) -> Result<Vec<Known>> {
    let ids = ids.map(|ids| named_welds(s, cmd, ids)).transpose()?;
    let welds: Vec<_> = s.doc.welds.iter().filter(|w| ids.as_ref().is_none_or(|ids| ids.contains(&w.id))).collect();
    if documents == 0 || welds.is_empty() {
        return Ok(Vec::new());
    }
    if welds.len().saturating_mul(documents) > MAX_COMPARED {
        let why = format!("{} welds with {documents} each is over {MAX_COMPARED} comparisons: name fewer", welds.len());
        return Err(bad(cmd, why));
    }
    s.tie_welds_to_model();
    // (a model that cannot be placed: the parts are then known by name alone)
    let world = s.world_state().ok();
    let mut measured: BTreeMap<String, Part> = BTreeMap::new();
    let mut part = |name: String| measured.entry(name.clone()).or_insert_with(|| part_of(&s.doc, world.as_deref(), &name)).clone();
    let bodies: Vec<_> = world.iter().flat_map(|world| world.bodies.iter()).collect();
    let known = welds.into_iter().map(|w| {
        // its picks found again by name, as its beads were
        let now = follow_picks(&w.settings, &bodies).ok();
        let parts = s.doc.weld_parts(w).into_iter().map(&mut part);
        let parts = parts.map(|own| joined(own, now.as_ref(), world.as_deref())).collect();
        Known { id: w.id, name: w.name(), settings: w.settings.clone(), parts }
    });
    Ok(known.collect())
}

/// `part` of `world` with its thickness where `weld`, whose picks lie on `world`, joins it; with none
/// where the weld's picks are lost.
pub(super) fn joined(part: Part, weld: Option<&WeldSettings>, world: Option<&solidcraft_doc::ModelState>) -> Part {
    match (world.and_then(|world| world.body(&part.name)), weld) {
        (Some(body), Some(weld)) => part.at_joint(&body.body, weld),
        _ => Part { thickness_mm: None, ..part },
    }
}

/// `points` with their sizes in the unit of `doc`, as every other word of a weld is told.
pub(super) fn in_design_unit(doc: &Document, points: Vec<Point>) -> Vec<Point> {
    let unit = solidcraft_doc::expr::length_unit_or_mm(&doc.units);
    let mm_per_unit = solidcraft_doc::expr::unit_info(unit).map_or(1.0, |(_, mm)| mm);
    points.into_iter().map(|point| point.in_unit(unit, mm_per_unit)).collect()
}

/// The welds asked for against `procedures`, those of `place`.
pub(super) fn check(s: &Session, cmd: &str, params: WeldCoverCheckParams, mut procedures: Vec<WeldProcedure>, place: &str) -> Result<Value> {
    if let Some(number) = &params.number {
        procedures.retain(|own| own.number == *number);
        if procedures.is_empty() {
            return Err(bad(cmd, format!("{place} has no weld procedure `{number}`")));
        }
    }
    let against = |weld: Known| {
        let mut compared: Vec<_> = procedures.iter().map(|own| (own, own.cover.compare(&weld.settings, &weld.parts))).collect();
        compared.sort_by_key(|(_, points)| worst(points));
        let fits = compared.into_iter().map(|(own, points)| WeldProcedureFit {
            number: own.number.clone(),
            preliminary: own.preliminary,
            fit: worst(&points).into(),
            points: in_design_unit(&s.doc, points).into_iter().map(WeldCoverPoint::of_procedure).collect(),
        });
        WeldAgainstProcedures { id: weld.id, name: weld.name, procedures: fits.collect() }
    };
    let welds = known(s, cmd, params.ids, procedures.len())?.into_iter().map(against).collect();
    reply(cmd, &WeldCoverChecked { welds, param_warnings: Vec::new() })
}

#[cfg(test)]
#[path = "weld_cover_tests.rs"]
mod tests;
