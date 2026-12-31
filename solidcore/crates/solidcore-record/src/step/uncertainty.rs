//! AP242 editions 1–4, `consistent_uncertainty` WR1 (ISO 10303-1228,
//! representation with uncertainty). Compare the names in each context's SET
//! before the units reader selects one distance for geometry.
//!
//! Origin: new in solidcore, from the public EXPRESS rule.
//!
//! Deviations: report an incomplete check at the limits below. WR2 and WR3
//! concern representations and item qualifiers, outside this context check.

use std::collections::{BTreeMap, BTreeSet};

use super::p21::{Entity, Exchange, Param};
use super::protocol::{Protocol, declared};

const CONTEXT: &str = "GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT";
const MEASURE: &str = "UNCERTAINTY_MEASURE_WITH_UNIT";
const RULE: &str = "consistent_uncertainty WR1";

/// Keep a hostile file from turning a short reference list into a large report,
/// or repeatedly comparing a long string shared by many contexts.
const MAX_NOTES: usize = 64;
const MAX_MEMBERS: usize = 65_536;
const MAX_NAME_BYTES: usize = 16 << 20;

/// A simple instance includes the inherited attributes. In a complex instance
/// the parent has its own record. Never take a description for a missing name.
fn attributes<'a>(e: &'a Entity, kind: &str, parent: &str) -> Option<&'a [Param]> {
    let mut records = e.records.iter().filter(|r| r.name == kind);
    let params = records.next()?.params.as_slice();
    if records.next().is_some() {
        return None;
    }
    if e.is_complex() {
        e.has(parent).then_some(params)
    } else {
        params.get(2..)
    }
}

fn name(e: &Entity) -> Option<&str> {
    let [Param::Str(name), _] = attributes(e, MEASURE, "MEASURE_WITH_UNIT")? else {
        return None;
    };
    Some(name)
}

/// A finding on the original exchange, before any choice of geometric tolerance.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    /// The representation context, absent for a check of the file as a whole.
    pub context: Option<u64>,
    /// The condition, source ids and reason for failure or uncertainty.
    pub detail: String,
}

/// Problems checking uncertainty names in the actual Part 21 population.
/// Each failure identifies the context and both measures. A broken reference
/// or unknown edition leaves the check indeterminate, never a successful check.
/// An empty result only establishes WR1 for this exchange.
#[must_use]
pub fn check(ex: &Exchange) -> Vec<Finding> {
    check_with(ex, || Ok::<_, std::convert::Infallible>(())).unwrap_or_else(|never| match never {})
}

/// Check the same names as [`check`], polling at entry, after each 1024 entries
/// and before returning. Count duplicate ids, entities and individual SET members
/// together, so even one large context can be cancelled.
///
/// # Errors
/// A failed poll discards the partial findings and returns the caller's error.
pub fn check_with<E>(
    ex: &Exchange,
    mut poll: impl FnMut() -> Result<(), E>,
) -> Result<Vec<Finding>, E> {
    const INTERVAL: usize = 1024;
    poll()?;
    let mut remaining = INTERVAL;
    let findings = scan(ex, || {
        remaining -= 1;
        if remaining == 0 {
            remaining = INTERVAL;
            poll()?;
        }
        Ok::<_, E>(())
    })?;
    poll()?;
    Ok(findings)
}

fn scan<E>(ex: &Exchange, mut tick: impl FnMut() -> Result<(), E>) -> Result<Vec<Finding>, E> {
    let schema = declared(&ex.schemas);
    if !matches!(schema.protocol, Protocol::Ap242(Some(_)))
        || schema.warning.is_some()
        || ex.schemas.len() != 1
    {
        return Ok(vec![Finding {
            context: None,
            detail: format!("{RULE} not checked: expected one known AP242 edition"),
        }]);
    }
    let label = format!("{} {RULE}", schema.protocol);
    let mut notes = Vec::new();
    let mut bytes = MAX_NAME_BYTES;
    if ex.duplicates.len() > MAX_MEMBERS {
        return Ok(vec![Finding {
            context: None,
            detail: format!("{label} not checked: too many duplicate entity ids"),
        }]);
    }
    let mut duplicates = BTreeSet::new();
    for &id in &ex.duplicates {
        tick()?;
        duplicates.insert(id);
    }
    for (&id, entity) in &ex.entities {
        tick()?;
        if notes.len() >= MAX_NOTES {
            break;
        }
        // Part 21 keeps only the first definition. Even a retained non-context
        // can hide a context, so neither order identifies a reliable owner.
        if duplicates.contains(&id) {
            notes.push(Finding {
                context: None,
                detail: format!("{label} indeterminate: duplicate entity id #{id} may hide an uncertainty context"),
            });
            continue;
        }
        if !entity.has(CONTEXT) {
            continue;
        }
        let here = |detail| Finding {
            context: Some(id),
            detail,
        };
        let Some([Param::List(members)]) = attributes(entity, CONTEXT, "REPRESENTATION_CONTEXT")
        else {
            notes.push(here(format!(
                "{label} indeterminate: context #{id} has no readable uncertainty set"
            )));
            continue;
        };
        if members.is_empty() || members.len() > MAX_MEMBERS {
            notes.push(here(format!(
                "{label} indeterminate: context #{id} has an empty or oversized uncertainty set"
            )));
            continue;
        }
        let mut names = BTreeMap::new();
        let mut seen = BTreeSet::new();
        for member in members {
            tick()?;
            if notes.len() >= MAX_NOTES {
                break;
            }
            let Some(uid) = member.as_ref_id() else {
                notes.push(here(format!("{label} indeterminate: context #{id} has a non-reference in its uncertainty set")));
                continue;
            };
            if !seen.insert(uid) || duplicates.contains(&uid) {
                notes.push(here(format!("{label} indeterminate: context #{id} repeats or cannot disambiguate measure #{uid}")));
                continue;
            }
            let Some(key) = ex.get(uid).and_then(name) else {
                notes.push(here(format!("{label} indeterminate: context #{id} cannot read the uncertainty name from #{uid}")));
                continue;
            };
            let Some(left) = bytes.checked_sub(key.len()) else {
                notes.push(here(format!(
                    "{label} incomplete: name comparison limit reached in context #{id} at #{uid}"
                )));
                return Ok(notes);
            };
            bytes = left;
            let first = *names.entry(key).or_insert(uid);
            if first != uid {
                notes.push(here(format!("{label} failed: context #{id} gives measures #{first} and #{uid} the same uncertainty name")));
            }
        }
    }
    if notes.len() >= MAX_NOTES {
        notes.push(Finding {
            context: None,
            detail: format!("{label} stopped after {MAX_NOTES} findings"),
        });
    }
    Ok(notes)
}
