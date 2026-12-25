//! Variables that vary together, because one cause moves them all: parts from one batch, bores
//! machined in one setup.
//!
//! A [`SharedEffect`] gives a group of variables one correlation. It changes how a closing dimension
//! spreads and which parts a simulation draws. The worst case never reads it: every part may still
//! be at its worst limit.
//!
//! Only normal processes take part. Two normal values can have any correlation. Values of other
//! shapes cannot (a uniform one never follows a normal one exactly), and drawing them together would
//! change their shape.

use std::collections::{BTreeMap, BTreeSet};

use cad_geom::correlation::{Correlation, CorrelationRefused};
use thiserror::Error;

use super::{Process, Study, StudyRefusal, Variable};

/// Most shared effects of one study.
pub const MAX_SHARED_EFFECTS: usize = 1024;

/// Variables of which every two have the same correlation.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SharedEffect {
    /// The variables' indices in the study, at least 2.
    pub variables: Vec<usize>,
    /// 1: always off by the same number of their standard deviations. 0: independent. -1: always
    /// opposite.
    pub correlation: f64,
}

/// Why a shared effect is refused.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum SharedEffectRefusal {
    #[error("`variables` must name at least 2 variables")]
    TooFew,
    #[error("variables[{item}]: the study has no such variable")]
    NoSuchVariable { item: usize },
    #[error("variables[{item}]: `{name}` is named twice")]
    NamedTwice { item: usize, name: String },
    #[error("variables[{item}]: `{name}` needs a `process` of kind `normal` to vary together with others")]
    NotNormal { item: usize, name: String },
    #[error("`correlation` must be from -1 to 1")]
    Correlation,
    #[error("shared_effects[{first}] already gives the correlation of `{a}` and `{b}`")]
    PairTaken { first: usize, a: String, b: String },
}

/// The correlation of every pair the study's shared effects name, by the variables' indices, the lower
/// one first. The variables have been checked.
pub(super) fn pairs(study: &Study) -> Result<Vec<(usize, usize, f64)>, StudyRefusal> {
    if study.shared_effects.len() > MAX_SHARED_EFFECTS {
        return Err(StudyRefusal::TooManySharedEffects);
    }
    // No pair is taken twice, so the variables bound the work and not the effects.
    let mut given = BTreeMap::new();
    for (index, effect) in study.shared_effects.iter().enumerate() {
        let refused = |why| StudyRefusal::SharedEffect { index, why };
        check(effect, &study.variables).map_err(refused)?;
        for (at, &a) in effect.variables.iter().enumerate() {
            for &b in effect.variables.iter().skip(at + 1) {
                if let Some((first, _)) = given.insert((a.min(b), a.max(b)), (index, effect.correlation)) {
                    return Err(refused(SharedEffectRefusal::PairTaken { first, a: name(study, a), b: name(study, b) }));
                }
            }
        }
    }
    Ok(given.into_iter().map(|((a, b), (_, correlation))| (a, b, correlation)).collect())
}

/// The matrix of `pairs` over the variables `places`, ascending, which hold every variable of a pair.
pub(super) fn matrix(study: &Study, pairs: &[(usize, usize, f64)], places: &[usize]) -> Result<Correlation, StudyRefusal> {
    let place = |variable: usize| places.partition_point(|&p| p < variable);
    let pairs: Vec<_> = pairs.iter().map(|&(a, b, correlation)| (place(a), place(b), correlation)).collect();
    Correlation::new(places.len(), &pairs).map_err(|why| match why {
        CorrelationRefused::Impossible(at) => {
            let index = places.get(at).copied().unwrap_or_default();
            StudyRefusal::ImpossibleTogether { index, name: name(study, index) }
        }
        why => StudyRefusal::SharedEffects(why),
    })
}

fn name(study: &Study, variable: usize) -> String {
    study.variables.get(variable).map(|v| v.name.clone()).unwrap_or_default()
}

fn check(effect: &SharedEffect, variables: &[Variable]) -> Result<(), SharedEffectRefusal> {
    if effect.variables.len() < 2 {
        return Err(SharedEffectRefusal::TooFew);
    }
    if !(-1.0..=1.0).contains(&effect.correlation) {
        return Err(SharedEffectRefusal::Correlation);
    }
    let mut named = BTreeSet::new();
    for (item, &index) in effect.variables.iter().enumerate() {
        let Some(variable) = variables.get(index) else { return Err(SharedEffectRefusal::NoSuchVariable { item }) };
        if !named.insert(index) {
            return Err(SharedEffectRefusal::NamedTwice { item, name: variable.name.clone() });
        }
        if !matches!(variable.process, Process::Normal { .. }) {
            return Err(SharedEffectRefusal::NotNormal { item, name: variable.name.clone() });
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "shared_effect_tests.rs"]
mod tests;
