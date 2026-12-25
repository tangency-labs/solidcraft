//! Causes that several variables share, such as two seats machined in one clamping.
//!
//! A [`SharedEffect`] is part of the spread stated for each variable it acts on and not added to it:
//! a measured spread already holds it. The variable keeps the rest as its own. So the effect cancels
//! in a difference and adds up in a sum, and takes its own row among the variance shares.
//!
//! The worst case never reads it: every part may still be at its worst limit. Only normal processes
//! take part; what is left of another shape without a normal part has no shape of its own.

use std::collections::{BTreeMap, BTreeSet};

use cad_geom::shared_spread::{own_spread, shared_part};
use thiserror::Error;

use super::refusal::name_refusal;
use super::{Influence, MAX_VARIABLES, NameRefusal, Process, Study, StudyRefusal, Variable};

/// One cause that moves several variables at once. It has no process of its own: it is normal, about
/// a mean of 0.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SharedEffect {
    /// Unique among the study's shared effects.
    pub name: String,
    /// Its standard deviation in mm.
    pub sigma: f64,
    pub acts_on: Vec<ActsOn>,
}

/// How strongly a shared effect moves one variable.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ActsOn {
    /// The variable's index in the study.
    pub variable: usize,
    /// How far the variable moves for each mm of the effect; below 0 the opposite way.
    pub factor: f64,
}

/// Why a shared effect is refused.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum SharedEffectRefusal {
    #[error(transparent)]
    Name(NameRefusal),
    #[error("shared_effects[{first}] has the same name")]
    NameTaken { first: usize },
    #[error("`sigma` must be finite and >= 0")]
    Sigma,
    #[error("`acts_on` must name at least 1 variable")]
    NoVariables,
    #[error("acts_on[{item}]: the study has no such variable")]
    NoSuchVariable { item: usize },
    #[error("acts_on[{item}]: `{variable}` is named twice")]
    NamedTwice { item: usize, variable: String },
    #[error("acts_on[{item}]: `factor` must be finite and non-zero")]
    Factor { item: usize },
    #[error("acts_on[{item}]: `{variable}` needs a `process` of kind `normal`")]
    NotNormal { item: usize, variable: String },
    #[error(
        "acts_on[{item}]: the shared part of `{variable}` is larger than its whole spread, which includes it: give the effect a smaller `sigma` or `factor`"
    )]
    TooLarge { item: usize, variable: String },
}

/// A checked study's shared effects and what they leave to the variables.
pub(super) struct Shared<'a> {
    pub effects: &'a [SharedEffect],
    /// The standard deviation each variable has of its own, for those an effect acts on.
    own: BTreeMap<usize, f64>,
}

impl<'a> Shared<'a> {
    /// The variables have been checked.
    pub fn of(study: &'a Study) -> Result<Self, StudyRefusal> {
        let effects = study.shared_effects.as_slice();
        // Each is one more source beside the variables' own, and the maths takes so many sources.
        if !effects.is_empty() && effects.len() + study.variables.len() > MAX_VARIABLES {
            return Err(StudyRefusal::TooManySources);
        }
        let mut names = BTreeMap::new();
        let mut parts: BTreeMap<usize, Vec<f64>> = BTreeMap::new();
        let mut own = BTreeMap::new();
        for (index, effect) in effects.iter().enumerate() {
            let refused = |why| StudyRefusal::SharedEffect { index, name: effect.name.clone(), why };
            if let Some(why) = name_refusal(&effect.name) {
                return Err(refused(SharedEffectRefusal::Name(why)));
            }
            if let Some(first) = names.insert(effect.name.as_str(), index) {
                return Err(refused(SharedEffectRefusal::NameTaken { first }));
            }
            check(effect, &study.variables).map_err(refused)?;
            for (item, acts) in effect.acts_on.iter().enumerate() {
                let Some(variable) = study.variables.get(acts.variable) else { continue };
                // The variables were checked, so there is a spread.
                let sigma = variable.spread().ok().flatten().map_or(0.0, |s| s.sigma);
                let parts = parts.entry(acts.variable).or_default();
                parts.push(acts.factor * effect.sigma);
                let left =
                    own_spread(sigma, parts).ok_or_else(|| refused(SharedEffectRefusal::TooLarge { item, variable: variable.name.clone() }))?;
                own.insert(acts.variable, left);
            }
        }
        Ok(Self { effects, own })
    }

    /// What `variable`, whose whole spread is `sigma`, has of it on its own.
    pub fn own(&self, variable: usize, sigma: f64) -> f64 {
        self.own.get(&variable).copied().unwrap_or(sigma)
    }

    /// The effects that act on one of `influences`, each with the standard deviation it gives the
    /// closing dimension. 0 when it cancels.
    pub fn parts(&self, influences: &[Influence]) -> Vec<(usize, f64)> {
        if self.effects.is_empty() {
            return Vec::new();
        }
        let sensitivity: BTreeMap<usize, f64> = influences.iter().map(|i| (i.variable, i.sensitivity)).collect();
        let parts = self.effects.iter().enumerate().map(|(index, effect)| {
            let loads: Vec<(f64, f64)> = effect.acts_on.iter().filter_map(|a| Some((*sensitivity.get(&a.variable)?, a.factor))).collect();
            (!loads.is_empty()).then(|| (index, shared_part(effect.sigma, &loads)))
        });
        parts.flatten().collect()
    }
}

fn check(effect: &SharedEffect, variables: &[Variable]) -> Result<(), SharedEffectRefusal> {
    if !effect.sigma.is_finite() || effect.sigma < 0.0 {
        return Err(SharedEffectRefusal::Sigma);
    }
    if effect.acts_on.is_empty() {
        return Err(SharedEffectRefusal::NoVariables);
    }
    let mut named = BTreeSet::new();
    for (item, acts) in effect.acts_on.iter().enumerate() {
        let Some(variable) = variables.get(acts.variable) else { return Err(SharedEffectRefusal::NoSuchVariable { item }) };
        let name = || variable.name.clone();
        if !named.insert(acts.variable) {
            return Err(SharedEffectRefusal::NamedTwice { item, variable: name() });
        }
        if !acts.factor.is_finite() || acts.factor == 0.0 {
            return Err(SharedEffectRefusal::Factor { item });
        }
        if !matches!(variable.process, Process::Normal { .. }) {
            return Err(SharedEffectRefusal::NotNormal { item, variable: name() });
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "shared_effect_tests.rs"]
mod tests;
