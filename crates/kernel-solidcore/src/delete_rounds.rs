//! Delete Face of every round up to a radius: solidcore says which faces they are
//! ([`solidcore_ops::blend::rounds_up_to`]), [`crate::delete_faces`] takes them off, and this
//! module finds the largest set of them that comes off.
//!
//! The rounds joined along smooth edges are one set, as Delete Face wants a tangent chain whole.
//! All the sets go first, as one pick. A pick that is refused is halved, and each half is asked
//! of the body as it then is, so few refused sets among many cost few heals. A set refused on its
//! own is asked again only once another has come off since: the round that was in its way may be
//! gone. Every step is a Delete Face, and each leaves a whole body.

use std::collections::{BTreeMap, BTreeSet};

use crate::body::Body;
use crate::history::FaceOrigin;
use crate::{KernelError, Result, delete_faces, knowing_earlier_bodies};

pub use solidcraft_kernel_api::op_values::{RoundSet, RoundsKept};

/// A body with its rounds up to a radius taken off, over solidcore's body: the interface's.
pub type RoundsOff = solidcraft_kernel_api::op_values::RoundsOff<Body>;

/// The rounds of `body` of radius `limit` (mm) or less, in the sets that come off together.
///
/// # Errors
/// A mesh body, a limit that is not over 0, a body the kernel cannot read; a stop.
pub fn rounds_up_to(body: &Body, limit: f64) -> Result<Vec<RoundSet>> {
    body.require_brep("Delete Face")?;
    if !limit.is_finite() || limit <= 0.0 {
        return Err(KernelError::Invalid("Delete Face: the largest radius must be more than 0".into()));
    }
    let form = body.ops_body_result("rounds up to a radius", || KernelError::Invalid("Delete Face: this body has no faces to read".into()))?;
    let find = || solidcore_ops::blend::rounds_up_to(&form.0, &form.1, limit);
    let sets = match solidcraft_smlib::stop::token() {
        Some(token) => solidcore_ops::cancel::within(&token, find),
        None => find(),
    }
    .map_err(|e| crate::body::ops_failure("finding the rounds up to a radius", e))?;
    Ok(sets.into_iter().map(|s| RoundSet { faces: s.faces, radii: s.radii, rounds: s.rounds }).collect())
}

/// Whether the work on this thread was stopped: an error then is the stop, not a refusal.
fn stopped() -> bool {
    crate::watch::stopped() || solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped())
}

/// Where the faces of the body given are on the body as it now is: `at[i]` the faces face `i`
/// has become.
struct Whereabouts(Vec<BTreeSet<usize>>);

impl Whereabouts {
    /// The faces `set` has become; none where they have all gone.
    fn of(&self, set: &RoundSet) -> BTreeSet<usize> {
        set.faces.iter().filter_map(|&f| self.0.get(f)).flatten().copied().collect()
    }

    /// Follow every face through one Delete Face by the history of the body it made.
    fn step(&mut self, healed: &Body) -> Result<()> {
        let history =
            healed.history().ok_or_else(|| KernelError::Internal("Delete Face: a healed body does not say where its faces came from".into()))?;
        let mut became: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
        for (now, face) in history.faces.iter().enumerate() {
            for origin in &face.origins {
                if let FaceOrigin::Face { operand: 0, face: before } = origin {
                    became.entry(*before).or_default().insert(now);
                }
            }
        }
        for at in &mut self.0 {
            *at = at.iter().filter_map(|f| became.get(f)).flatten().copied().collect();
        }
        Ok(())
    }
}

/// Take off the rounds of `body` of radius `limit` (mm) or less, as many of them as come off.
/// `before`: what [`knowing_earlier_bodies`] wants for `body`; it holds only until a step has
/// changed the body.
///
/// # Errors
/// [`rounds_up_to`]'s; a stop, or an internal error of a Delete Face. A round that cannot be taken
/// off is no error: it is in [`RoundsOff::kept`].
pub fn delete_rounds(body: &Body, limit: f64, before: Vec<Option<(usize, Body)>>) -> Result<RoundsOff> {
    let _span = solidcraft_profile::span("kernel", "delete_rounds");
    let sets = rounds_up_to(body, limit)?;
    let mut now = Whereabouts((0..body.face_count()).map(|f| BTreeSet::from([f])).collect());
    let mut steps: Vec<Body> = Vec::new();
    let mut taken: Vec<usize> = Vec::new();
    // each set refused on its own, with why and how many steps there were when it was asked
    let mut refused: BTreeMap<usize, (String, usize)> = BTreeMap::new();
    let mut asks: Vec<Vec<usize>> = Vec::new();
    if !sets.is_empty() {
        asks.push((0..sets.len()).collect());
    }
    while let Some(ask) = asks.pop() {
        let faces: BTreeSet<usize> = ask.iter().filter_map(|&i| sets.get(i)).flat_map(|s| now.of(s)).collect();
        let faces: Vec<usize> = faces.into_iter().collect();
        if faces.is_empty() {
            // gone with the rounds taken off before them
            taken.extend(ask);
        } else {
            let on = steps.last().unwrap_or(body);
            let healed =
                if steps.is_empty() { knowing_earlier_bodies(before.clone(), || delete_faces(on, &faces)) } else { delete_faces(on, &faces) };
            match healed {
                Ok(healed) => {
                    now.step(&healed)?;
                    steps.push(healed);
                    taken.extend(ask);
                }
                Err(e @ (KernelError::Internal(_) | KernelError::Stopped(_))) => return Err(e),
                Err(e) if stopped() => return Err(e),
                Err(e) => match ask.as_slice() {
                    [one] => {
                        refused.insert(*one, (e.to_string(), steps.len()));
                    }
                    many => {
                        let (first, rest) = many.split_at(many.len().div_ceil(2));
                        asks.push(rest.to_vec());
                        asks.push(first.to_vec());
                    }
                },
            }
        }
        if asks.is_empty() {
            // ask again those refused before the last step; each needs a new step to be asked
            // once more, and there are no more steps than sets
            if let Some(&again) = refused.iter().find(|(_, (_, at))| *at < steps.len()).map(|(i, _)| i) {
                refused.remove(&again);
                asks.push(vec![again]);
            }
        }
    }
    taken.sort_unstable();
    let points = if refused.is_empty() { None } else { crate::surface_untrim::face_points(body).ok() };
    let kept = refused
        .into_iter()
        .filter_map(|(i, (why, _))| {
            let set = sets.get(i)?.clone();
            let at = set.faces.first().and_then(|&f| points.as_ref()?.get(f).copied());
            Some(RoundsKept { set, at, why })
        })
        .collect();
    let taken = taken.into_iter().filter_map(|i| sets.get(i).cloned()).collect();
    Ok(RoundsOff { steps, taken, kept })
}

#[cfg(test)]
#[path = "delete_rounds_tests.rs"]
mod tests;
