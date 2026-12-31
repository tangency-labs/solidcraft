//! The rounds of a body up to a radius ([`solidcore::blend::find_rounds`]) in the record's face
//! numbers: which faces they are, joined into the sets that come off together. Ops maps the
//! numbers; what a round is, and its radius, is the kernel's rule.

use solidcore::blend::find_rounds::{self, find_rounds, up_to, wide_up_to};

use crate::body::Body;
use crate::session::with_body;
use crate::{Error, Order, Result};

/// Rounds joined along smooth edges, with the corner patches they end in.
#[derive(Clone, Debug, PartialEq)]
pub struct RoundSet {
    /// Its faces (record face indices), ascending.
    pub faces: Vec<usize>,
    /// The smallest and the largest radius of its rounds, mm (a varying round's is its largest).
    pub radii: [f64; 2],
    /// How many rounds it has; the corner patches are not counted.
    pub rounds: usize,
    /// The sets that share a vertex with it, by index in the list it is in.
    pub beside: Vec<usize>,
}

/// The rounds of a body up to a radius.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RoundsUpTo {
    /// The sets to take off.
    pub sets: Vec<RoundSet>,
    /// The faces left out because they turn more than 150 degrees, as a tapered part's designed end
    /// does ([`solidcore::blend::find_rounds::FoundRounds::wide`]), each a set of its own.
    pub wide: Vec<RoundSet>,
}

/// The rounds of `body` of radius `limit` or less. `order` is the body's record order. The body
/// is read on a copy.
///
/// # Errors
/// [`Error::Argument`] for a limit that is not a finite number over 0; the kernel's own for a body
/// it cannot copy or read; a stop.
pub fn rounds_up_to(body: &Body, order: &Order, limit: f64) -> Result<RoundsUpTo> {
    if !limit.is_finite() || limit <= 0.0 {
        return Err(Error::Argument);
    }
    let (copy, mapped) = body.copy_with_order(order)?;
    let (sets, wide) = with_body("rounds_up_to", &copy, |k, b| {
        let found = find_rounds(k, b)?;
        Ok(Ok((up_to(&found, limit), wide_up_to(&found, limit))))
    })??;
    let index = mapped.record_faces();
    let numbered = |sets: Vec<find_rounds::RoundSet>| {
        sets.into_iter()
            .map(|set| {
                let mut faces: Vec<usize> = set
                    .faces
                    .iter()
                    .filter_map(|f| index.get(f).map(|&i| i as usize))
                    .collect();
                faces.sort_unstable();
                RoundSet {
                    faces,
                    radii: set.radii,
                    rounds: set.rounds,
                    beside: set.beside,
                }
            })
            .collect()
    };
    Ok(RoundsUpTo {
        sets: numbered(sets),
        wide: numbered(wide),
    })
}
