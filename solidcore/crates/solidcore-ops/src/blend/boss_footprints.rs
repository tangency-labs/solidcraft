//! The bosses standing on a face, by their footprints: what an application closes in a face's
//! outline before it keeps a concave round's material over that outline ([`super::carry_on`]).
//! The kernel says which they are ([`solidcore::blend::boss_footprints`]).

use solidcore::blend::boss_footprints;

use crate::body::Body;
use crate::session::with_body;
use crate::{Error, Order, Result};

impl Body {
    /// A point on the foot of each boss standing on flat record face `face`, the loop holding
    /// record edge `but` left out. A boss here is what stands on an inner loop of the face whose
    /// edges are all concave, of any number of faces, with no hole in it, through or blind: a
    /// hole or a pocket in the face is none, and neither is a tube or a bored pin, however its
    /// faces are split. The body is only read.
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the faces or edges; those of
    /// [`Body::copy_with_order`]; the kernel's error.
    pub fn boss_footprints(&self, order: &Order, face: usize, but: usize) -> Result<Vec<[f64; 3]>> {
        if face >= order.faces.len() || but >= order.edges.len() {
            return Err(Error::Argument);
        }
        let (copy, order) = self.copy_with_order(order)?;
        let support = *order.faces.get(face).ok_or(Error::Argument)?;
        let but = *order.edges.get(but).ok_or(Error::Argument)?;
        with_body("boss_footprints", &copy, |k, b| {
            let found = boss_footprints::boss_footprints(k, b, support, but)?;
            Ok(Ok(found.into_iter().map(|p| [p.x, p.y, p.z]).collect()))
        })?
    }
}
