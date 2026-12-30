//! Causes that several variables share, such as two seats machined in one clamping.
//!
//! A [`SharedEffect`] is part of the spread stated for each variable it acts on and not added to it:
//! a measured spread already holds it. The variable keeps the rest as its own. So the effect cancels
//! in a difference and adds up in a sum, and takes its own row among the variance shares.
//!
//! The worst case never reads it: every part may still be at its worst limit. Only normal processes
//! take part: taking a normal part out of another shape leaves none that could be drawn.

use std::collections::{BTreeMap, BTreeSet};

use cad_geom::process_spread::ProcessKind;
use cad_geom::shared_spread::{Load, own_spread, shared_part};
use thiserror::Error;

use super::correlation::Group;
use super::refusal::name_refusal;
use super::{Influence, NameRefusal, Study, StudyRefusal, Variable};

/// Most shared effects of one study.
pub const MAX_SHARED_EFFECTS: usize = 256;

/// One cause that moves several variables at once. It has no process of its own: it is normal, about
/// a mean of 0.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SharedEffect {
    /// Unique among the study's shared effects.
    pub name: String,
    /// Its standard deviation in mm.
    pub std_dev: f64,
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

impl SharedEffect {
    /// Which column of random values a simulation draws for it: one made from its name, which a
    /// variable of the same name does not share.
    #[must_use]
    pub fn draw_number(&self) -> u32 {
        super::simulation::draw_number(&format!("shared effect\n{}", self.name))
    }
}

/// Why a shared effect is refused.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum SharedEffectRefusal {
    #[error(transparent)]
    Name(NameRefusal),
    #[error("shared effect {} has the same name", .first + 1)]
    NameTaken { first: usize },
    #[error("`std_dev` must be finite and >= 0")]
    StdDev,
    #[error("`acts_on` must name at least 1 variable")]
    NoVariables,
    #[error("row {}: the variable is not defined in this study", .item + 1)]
    NoSuchVariable { item: usize },
    #[error("row {}: `{variable}` is named twice", .item + 1)]
    NamedTwice { item: usize, variable: String },
    #[error("row {}: `factor` must be finite and non-zero", .item + 1)]
    Factor { item: usize },
    #[error("row {}: `{variable}` needs a normal `process`", .item + 1)]
    NotNormal { item: usize, variable: String },
    #[error(
        "row {}: the shared part of `{variable}` is larger than its whole spread, which includes it: give the effect a smaller `std_dev` or `factor`", .item + 1
    )]
    TooLarge { item: usize, variable: String },
}

/// A checked study's shared effects and what they leave to the variables.
pub(super) struct Shared<'a> {
    pub group: Option<Group>,
    pub effects: &'a [SharedEffect],
    /// The standard deviation each variable has of its own, for those an effect acts on.
    own: BTreeMap<usize, f64>,
}

impl<'a> Shared<'a> {
    /// The variables have been checked.
    pub fn of(study: &'a Study) -> Result<Self, StudyRefusal> {
        let effects = study.shared_effects.as_slice();
        if effects.len() > MAX_SHARED_EFFECTS {
            return Err(StudyRefusal::TooManySharedEffects);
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
                let (sigma, rounding) = variable.spread().ok().flatten().map_or((0.0, 0.0), |s| (s.sigma, s.sigma_rounding));
                let parts = parts.entry(acts.variable).or_default();
                parts.push(acts.factor * effect.std_dev);
                let left = own_spread(sigma, rounding, parts)
                    .ok_or_else(|| refused(SharedEffectRefusal::TooLarge { item, variable: variable.name.clone() }))?;
                own.insert(acts.variable, left);
            }
        }
        let group = study.correlation.as_ref().map(|table| Group::check(table, study)).transpose()?;
        Ok(Self { effects, own, group })
    }

    /// What `variable`, whose whole standard deviation is `sigma`, has of it on its own.
    pub fn own(&self, variable: usize, sigma: f64) -> f64 {
        self.own.get(&variable).copied().unwrap_or(sigma)
    }

    /// The effects that act on one of `influences`, each with the standard deviation it gives the
    /// closing dimension. 0 when it cancels.
    pub fn parts(&self, influences: &[Influence]) -> Vec<(usize, f64)> {
        if self.effects.is_empty() {
            return Vec::new();
        }
        let influences: BTreeMap<usize, &Influence> = influences.iter().map(|i| (i.variable, i)).collect();
        let parts = self.effects.iter().enumerate().map(|(index, effect)| {
            let load = |acts: &ActsOn| {
                let influence = influences.get(&acts.variable)?;
                Some(Load { weight: influence.sensitivity, rounding: influence.sensitivity_rounding, factor: acts.factor })
            };
            let loads: Vec<Load> = effect.acts_on.iter().filter_map(load).collect();
            (!loads.is_empty()).then(|| (index, shared_part(effect.std_dev, &loads)))
        });
        parts.flatten().collect()
    }
}

fn check(effect: &SharedEffect, variables: &[Variable]) -> Result<(), SharedEffectRefusal> {
    if !effect.std_dev.is_finite() || effect.std_dev < 0.0 {
        return Err(SharedEffectRefusal::StdDev);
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
        if !variable.spread().is_ok_and(|s| s.is_some_and(|s| s.kind == ProcessKind::Normal)) {
            return Err(SharedEffectRefusal::NotNormal { item, variable: name() });
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "shared_effect_tests.rs"]
mod tests;
