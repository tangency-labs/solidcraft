//! Fastener rationalization (`inspect.fastener_rationalize`, #24115): the library fasteners of the
//! assembly by SKU, and the rare SKUs that a longer screw of a common SKU could replace. A
//! replacement is proposed only where the longer screw fits the hole it sits in: it stops short of
//! a blind hole's floor (measured from the hole's stack, as `parts.fastener`'s `auto_length` does;
//! a tapped hole keeps a bottoming clearance of two thread pitches) or its extra length lies in
//! free space (sampled along the axis and on the screw's radius). A floor in the way drops the
//! proposal.

use std::collections::BTreeMap;

use serde_json::Value;

use super::CommandSpec;
use super::parts::stack::{LENGTH_EPS, Scene, WASHER_SLACK, clears_floor, screw_dims, seat_of, size_label};
use crate::params::{bad, num};
use crate::schema::fastener_rationalize::{Candidate, FastenerRationalize, FastenerRationalizeParams, Sku};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const CONTRACT: TypedContract<FastenerRationalizeParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new("inspect.fastener_rationalize", "Rationalize Fasteners", crate::checked!("inspect.fastener_rationalize", rationalize))
    .icon("measure")
    .noundo()
    .read_only()
    .contract(&CONTRACT)
    .output(output_schema_for::<FastenerRationalize>)
    .params(
        "max_orphan_count?: whole number (default 2: a SKU with that many fasteners or fewer is rare); max_extension_mm?: mm (default 5: the most a common SKU's length may exceed a rare one's) \
         → total_fasteners, unique_skus, skus: [{family, size, length, thread, count, occurrences: [ids]}], consolidation_candidates: [{from_sku, to_sku, affected_occurrences, delta_length_mm, reason, safe_verified}] \
         (a rare SKU, folded into a SKU of the same family, size and thread with more than max_orphan_count fasteners and a length longer by up to max_extension_mm; safe_verified: every screw was found in a hole \
         that takes the longer one, short of a blind floor (less two thread pitches in a tapped hole) or into free space; a blind floor in the way leaves the proposal out), potential_sku_reduction (candidates with safe_verified). \
         Counts the placed library screws, bolts, set screws and pins (parts with a length)",
    )];

/// A SKU: family, size, length (micrometres, to compare) and thread.
type Key = (String, String, i64, String);

/// One SKU's fasteners.
struct Group {
    family: String,
    size: String,
    length: f64,
    thread: String,
    occurrences: Vec<u64>,
}

impl Group {
    fn label(&self) -> String {
        let modeled = if self.thread == "modeled" { " (modeled)" } else { "" };
        format!("{} {}{modeled}", self.family, size_label(&self.family, &self.size, self.length))
    }
}

/// Whether a longer screw fits where one is seated.
enum Fits {
    /// It does: short of a blind floor, or in free space.
    Yes,
    /// No hole was found under it, but the axis is free as far as the longer screw reaches.
    Unchecked,
    /// The hole stacks could not be measured, for this reason.
    Unmeasured(String),
    /// A blind floor or another body is in the way.
    No,
}

fn rationalize(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "inspect.fastener_rationalize";
    let max_orphan = match p.get("max_orphan_count") {
        None | Some(Value::Null) => 2,
        Some(v) => {
            v.as_u64().filter(|n| *n <= 100_000).ok_or_else(|| bad(cmd, "`max_orphan_count` must be a whole number from 0 to 100000"))? as usize
        }
    };
    let max_extension = match p.get("max_extension_mm") {
        None | Some(Value::Null) => 5.0,
        Some(_) => num(p, "max_extension_mm")
            .filter(|x| (0.0..=1000.0).contains(x))
            .ok_or_else(|| bad(cmd, "`max_extension_mm` must be a number from 0 to 1000"))?,
    };

    let mut by_sku: BTreeMap<Key, Group> = BTreeMap::new();
    for (component, part) in &s.doc.parts {
        let Some(length) = part.length else { continue };
        let thread = part.thread.clone().unwrap_or_else(|| "cosmetic".to_string());
        let key = (part.family.clone(), part.size.clone(), (length * 1e6).round() as i64, thread.clone());
        let group = by_sku.entry(key).or_insert_with(|| Group {
            family: part.family.clone(),
            size: part.size.clone(),
            length,
            thread,
            occurrences: Vec::new(),
        });
        // (a copy at rest past the count of its pattern is not there)
        let there = |o: &&solidcraft_doc::Occurrence| o.component == *component && !s.doc.configs.resting_copies.contains(&o.id);
        group.occurrences.extend(s.doc.occurrences.iter().filter(there).map(|o| o.id));
    }
    let mut groups: Vec<Group> = by_sku.into_values().filter(|g| !g.occurrences.is_empty()).collect();
    for g in &mut groups {
        g.occurrences.sort_unstable();
    }
    let total: usize = groups.iter().map(|g| g.occurrences.len()).sum();

    let mut scene: Option<std::result::Result<Scene, String>> = None;
    let mut candidates = Vec::new();
    for from in &groups {
        let count = from.occurrences.len();
        let Some(dims) = screw_dims(&from.family, &from.size, from.length) else { continue };
        if count > max_orphan {
            continue;
        }
        // The common SKU: the most fasteners, then the least extra length.
        let target = groups
            .iter()
            .filter(|g| g.family == from.family && g.size == from.size && g.thread == from.thread)
            .filter(|g| {
                g.length > from.length + LENGTH_EPS && g.length - from.length <= max_extension + LENGTH_EPS && g.occurrences.len() > max_orphan
            })
            .max_by(|a, b| a.occurrences.len().cmp(&b.occurrences.len()).then(b.length.total_cmp(&a.length)));
        let Some(to) = target else { continue };
        let scene = scene.get_or_insert_with(|| Scene::new(s).map_err(|e| e.to_string())).as_ref();
        let (mut blocked, mut unchecked, mut unmeasured) = (0, 0, None);
        for occurrence in &from.occurrences {
            match fits(scene, s, *occurrence, dims, from.length, to.length) {
                Fits::Yes => {}
                Fits::Unchecked => unchecked += 1,
                Fits::Unmeasured(why) => unmeasured = Some(why),
                Fits::No => blocked += 1,
            }
        }
        if blocked > 0 {
            continue;
        }
        let delta = ((to.length - from.length) * 1e6).round() / 1e6;
        let safe = unchecked == 0 && unmeasured.is_none();
        let reason = if let Some(why) = unmeasured {
            format!(
                "{count} fastener(s) of a rare SKU, {} in the common one; the hole stacks could not be measured ({why}), so nothing was verified",
                to.occurrences.len()
            )
        } else if safe {
            format!(
                "{count} fastener(s) of a rare SKU, {} in the common one; each sits in a hole that takes the {delta} mm longer screw (blind floors, less two pitches in a tapped hole, and free space checked)",
                to.occurrences.len()
            )
        } else {
            format!(
                "{count} fastener(s) of a rare SKU, {} in the common one; {unchecked} not found in a hole stack, so only the free space along their axis was checked",
                to.occurrences.len()
            )
        };
        candidates.push(Candidate {
            from_sku: from.label(),
            to_sku: to.label(),
            affected_occurrences: from.occurrences.clone(),
            delta_length_mm: delta,
            reason,
            safe_verified: safe,
        });
    }
    let potential = candidates.iter().filter(|c| c.safe_verified).count();
    let skus: Vec<Sku> = groups
        .iter()
        .map(|g| Sku {
            family: g.family.clone(),
            size: g.size.clone(),
            length: g.length,
            thread: g.thread.clone(),
            count: g.occurrences.len(),
            occurrences: g.occurrences.clone(),
        })
        .collect();
    serde_json::to_value(FastenerRationalize {
        total_fasteners: total,
        unique_skus: skus.len(),
        skus,
        consolidation_candidates: candidates,
        potential_sku_reduction: potential,
    })
    .map_err(|e| bad(cmd, e.to_string()))
}

/// Whether the screw of length `from` seated at `occurrence` fits as one of length `to`.
fn fits(scene: std::result::Result<&Scene, &String>, s: &Session, occurrence: u64, (d, pitch): (f64, f64), from: f64, to: f64) -> Fits {
    let (seat, shank) = seat_of(s, occurrence);
    let scene = match scene {
        Ok(scene) => scene,
        Err(why) => return Fits::Unmeasured(why.clone()),
    };
    match scene.fit(seat, shank, d, WASHER_SLACK) {
        Some(fit) => match fit.floor {
            Some(floor) if clears_floor(to, floor, fit.tapped, pitch) => Fits::Yes,
            Some(_) => Fits::No,
            // Still inside the screw's own bore: nothing to check; past its exit, the free space.
            None if to <= fit.end + LENGTH_EPS => Fits::Yes,
            None if scene.free_span(seat, shank, from.max(fit.end), to, d) => Fits::Yes,
            None => Fits::No,
        },
        None if scene.free_span(seat, shank, from, to, d) => Fits::Unchecked,
        None => Fits::No,
    }
}
