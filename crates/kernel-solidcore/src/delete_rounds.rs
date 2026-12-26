//! Delete Face of every round up to a radius: solidcore says which faces they are
//! ([`solidcore_ops::blend::rounds_up_to`]), [`crate::delete_faces`] takes them off, and this
//! module works through them for as many as come off.
//!
//! The rounds joined along smooth edges are one set, as Delete Face wants a tangent chain whole.
//! All the sets go first, as one pick. A pick that is refused is halved, and each half is asked
//! of the body as it then is, so few refused sets among many cost few heals. A set refused on its
//! own is asked again once a set beside it, at a vertex of its own, has come off: the round that
//! was in its way may be gone. Two sets that only come off together, and that the halving parts,
//! both stay. It is one operation throughout, asked of different faces: each step is a Delete Face
//! and leaves a whole body.

use std::collections::{BTreeMap, BTreeSet};

use crate::body::Body;
use crate::delete_face::unexplained;
use crate::history::FaceOrigin;
use crate::{KernelError, Result, delete_faces, knowing_earlier_bodies};

pub use solidcraft_kernel_api::op_values::{RoundSet, RoundsKept, RoundsUpTo};

/// A body with its rounds up to a radius taken off, over solidcore's body: the interface's.
pub type RoundsOff = solidcraft_kernel_api::op_values::RoundsOff<Body>;

/// The rounds of `body` of radius `limit` (mm) or less, in the sets that come off together, and
/// the faces left out for how far they turn.
///
/// # Errors
/// A mesh body, a limit that is not over 0, a body the kernel cannot read; a stop.
pub fn rounds_up_to(body: &Body, limit: f64) -> Result<RoundsUpTo> {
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
    let ours = |sets: Vec<solidcore_ops::blend::RoundSet>| {
        sets.into_iter().map(|s| RoundSet { faces: s.faces, radii: s.radii, rounds: s.rounds, beside: s.beside }).collect()
    };
    Ok(RoundsUpTo { sets: ours(sets.sets), wide: ours(sets.wide) })
}

/// Why a face that turns more than 150 degrees is left on.
const TURNS_TOO_FAR: &str = "it turns more than 150 degrees, as the rounded end of a tapered part does";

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
    let RoundsUpTo { sets, wide } = rounds_up_to(body, limit)?;
    let mut now = Whereabouts((0..body.face_count()).map(|f| BTreeSet::from([f])).collect());
    let mut steps: Vec<Body> = Vec::new();
    let mut taken: Vec<usize> = Vec::new();
    // each set refused on its own, with why; and those of them a set beside has come off since
    let mut refused: BTreeMap<usize, String> = BTreeMap::new();
    let mut again: BTreeSet<usize> = BTreeSet::new();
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
            #[cfg(test)]
            tests::ASKED.with(|n| n.set(n.get() + 1));
            let on = steps.last().unwrap_or(body);
            // only a set refused on its own is told why
            let heal = || if ask.len() > 1 { unexplained(|| delete_faces(on, &faces)) } else { delete_faces(on, &faces) };
            let healed = if steps.is_empty() { knowing_earlier_bodies(before.clone(), heal) } else { heal() };
            match healed {
                Ok(healed) => {
                    now.step(&healed)?;
                    steps.push(healed);
                    let freed = ask.iter().filter_map(|&i| sets.get(i)).flat_map(|s| &s.beside);
                    again.extend(freed.filter(|i| refused.contains_key(i)));
                    taken.extend(ask);
                }
                Err(e @ (KernelError::Internal(_) | KernelError::Stopped(_))) => return Err(e),
                Err(e) if stopped() => return Err(e),
                Err(e) => match ask.as_slice() {
                    [one] => {
                        refused.insert(*one, e.to_string());
                    }
                    many => {
                        let (first, rest) = many.split_at(many.len().div_ceil(2));
                        asks.push(rest.to_vec());
                        asks.push(first.to_vec());
                    }
                },
            }
        }
        // each needs another set to have come off to be asked once more, so this ends
        if asks.is_empty()
            && let Some(i) = again.pop_first()
        {
            refused.remove(&i);
            asks.push(vec![i]);
        }
    }
    taken.sort_unstable();
    let points = if refused.is_empty() && wide.is_empty() { None } else { crate::surface_untrim::face_points(body).ok() };
    let left = |set: RoundSet, why: String| {
        let at = set.faces.first().and_then(|&f| points.as_ref()?.get(f).copied());
        RoundsKept { set, at, why }
    };
    let kept = refused.into_iter().filter_map(|(i, why)| Some(left(sets.get(i)?.clone(), why))).collect();
    let wide = wide.into_iter().map(|set| left(set, TURNS_TOO_FAR.into())).collect();
    let taken = taken.into_iter().filter_map(|i| sets.get(i).cloned()).collect();
    Ok(RoundsOff { steps, taken, kept, wide })
}

#[cfg(test)]
#[path = "delete_rounds_tests.rs"]
mod tests;
