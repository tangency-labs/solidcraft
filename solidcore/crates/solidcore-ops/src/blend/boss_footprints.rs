//! The bosses standing on a face, by their footprints: what an application closes in a face's
//! outline before it keeps a concave round's material over that outline ([`super::carry_on`]).
//! The kernel says which they are ([`solidcore::blend::boss_footprints`]).

use solidcore::blend::boss_footprints;

use crate::body::Body;
use crate::session::with_body;
use crate::{Error, Order, Result};

/// The footprints of what stands on a face ([`Body::boss_footprints`]): a point on each.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BossFootprints {
    /// Of the bosses with no hole in them: a face's outline may be closed there.
    pub bosses: Vec<[f64; 3]>,
    /// Of what else stands on the face, a boss with a hole in it above all: the outline stays
    /// open there. Filled in only where `bosses` is not empty.
    pub others: Vec<[f64; 3]>,
}

impl Body {
    /// The footprints of what stands on flat record face `face`, the loop holding record edge
    /// `but` left out. A boss here is what stands on an inner loop of the face and runs down to
    /// it from everywhere, of any number of faces and steps, its foot sharp or rounded, with no
    /// hole in it, through or blind. A tube or a bored pin is none, however its faces are split,
    /// and is listed apart; a hole or a pocket in the face is in neither list. The body is only
    /// read.
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the faces or edges; those of
    /// [`Body::copy_with_order`]; the kernel's error.
    pub fn boss_footprints(
        &self,
        order: &Order,
        face: usize,
        but: usize,
    ) -> Result<BossFootprints> {
        if face >= order.faces.len() || but >= order.edges.len() {
            return Err(Error::Argument);
        }
        let (copy, order) = self.copy_with_order(order)?;
        let support = *order.faces.get(face).ok_or(Error::Argument)?;
        let but = *order.edges.get(but).ok_or(Error::Argument)?;
        with_body("boss_footprints", &copy, |k, b| {
            let found = boss_footprints::boss_footprints(k, b, support, but)?;
            let points = |of: Vec<solidcore::Point3>| of.iter().map(|p| [p.x, p.y, p.z]).collect();
            Ok(Ok(BossFootprints {
                bosses: points(found.bosses),
                others: points(found.others),
            }))
        })?
    }
}
