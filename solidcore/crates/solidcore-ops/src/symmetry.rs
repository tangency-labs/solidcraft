//! Whether solids are their own mirror image in a plane ([`mirror_symmetric`]).

use crate::affine::reflection;
use crate::boolean::{boolean, union_all, BooleanOp};
use crate::{Body, Error, Result};

/// Whether the material of `parts`, solids already placed in one frame, is its own mirror image
/// in the plane through `origin` square to `normal`: the parts joined, less their mirror image,
/// leaves nothing. Decided on the faces and edges by the boolean, so a feature of any size above
/// the kernel's tolerance counts. A reflection keeps volume, so one difference is enough.
///
/// # Errors
/// [`Error::Argument`] for no parts or a plane that is not one; the kernel's error where a join,
/// the mirror or the difference fails.
pub fn mirror_symmetric(mut parts: Vec<Body>, origin: [f64; 3], normal: [f64; 3]) -> Result<bool> {
    let matrix = reflection(origin, normal)?;
    let whole = match parts.len() {
        0 => return Err(Error::Argument),
        1 => parts.pop().ok_or(Error::Argument)?,
        _ => union_all(parts)?,
    };
    let image = whole.copy()?;
    image.transform(&matrix)?;
    match boolean(whole, image, BooleanOp::Subtract) {
        Ok(left) => Ok(left.is_none()),
        Err(Error::EmptyRefuted { .. }) => Ok(false),
        Err(e) => Err(e),
    }
}
