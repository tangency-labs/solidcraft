//! Which way a body's material lies in it: the directions of its material's own axes 1, 2 and 3
//! (a wood's grain, a laminate's plies, a magnet's magnetisation), so the figures a material card
//! gives by axis can be read in the body.
//!
//! They are kept in the frame the body's geometry was made in, as its face colours' places are:
//! [`ModelBody::support_frame`] takes them to where a body is now, so they turn with the body when
//! it is moved, moved to another component or placed several times.

use cad_geom::affine::{directed_unit, direction_cosine};
use cad_geom::constraint::frame_normal;
use cad_values::Vec3;
use serde::{Deserialize, Serialize};

use crate::{DocError, Document, Mat, ModelBody, Result, apply_vector, mat_inverse, mat_mul};

/// How far from square two axes may be given: the cosine between them. A direction typed to four
/// decimals is within it.
const SQUARE: f64 = 1e-3;

/// The directions given to a body's material with `material.assign`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BodyMaterialAxes {
    /// The material they were given for. They say nothing about another one, so a body given
    /// another material, by a configuration too, has none.
    pub material: String,
    /// Unit vectors of the material's axes 1, 2 and 3 (a wood's L, R and T) in the frame the
    /// body's geometry was made in; an axis not listed was not said.
    #[serde(rename = "1", default, skip_serializing_if = "Option::is_none")]
    pub first: Option<[f64; 3]>,
    #[serde(rename = "2", default, skip_serializing_if = "Option::is_none")]
    pub second: Option<[f64; 3]>,
    #[serde(rename = "3", default, skip_serializing_if = "Option::is_none")]
    pub third: Option<[f64; 3]>,
}

/// The directions of a material's axes 1, 2 and 3, each a unit vector; `None` for one not known.
pub type AxisDirections = [Option<Vec3>; 3];

/// `given` as unit vectors square to each other. With two of them the third follows, right-handed;
/// with one the others stay unknown, as any turn about it fits.
pub fn material_axis_directions(given: AxisDirections) -> Result<AxisDirections> {
    let mut axes: AxisDirections = [None; 3];
    for (i, (axis, v)) in axes.iter_mut().zip(given).enumerate() {
        let Some(v) = v else { continue };
        *axis = Some(unit(v).ok_or_else(|| DocError::Invalid(format!("axis {} needs a direction with a length, not {v}", i + 1)))?);
    }
    let [first, second, third] = axes;
    for (a, b, x, y) in [(1, 2, first, second), (2, 3, second, third), (1, 3, first, third)] {
        let (Some(x), Some(y)) = (x, y) else { continue };
        if direction_cosine(x.into(), y.into()).is_none_or(|cosine| cosine.abs() > SQUARE) {
            return Err(DocError::Invalid(format!("axes {a} and {b} must be at right angles: {x} and {y} are not")));
        }
    }
    // Each axis is the normal of the other two, taken in turn.
    let normal = |x: Vec3, y: Vec3| unit(frame_normal(x.into(), y.into()).into());
    Ok(match axes {
        [Some(a), Some(b), None] => [Some(a), Some(b), normal(a, b)],
        [None, Some(b), Some(c)] => [normal(b, c), Some(b), Some(c)],
        [Some(a), None, Some(c)] => [Some(a), normal(c, a), Some(c)],
        said => said,
    })
}

/// `v` as a unit vector, whatever its length; `None` for one with none or that isn't finite.
fn unit(v: Vec3) -> Option<Vec3> {
    let [x, y, z] = directed_unit(v.into())?;
    // No `-0`.
    Some(Vec3::new(x + 0.0, y + 0.0, z + 0.0))
}

fn turned(m: &Mat, axes: AxisDirections) -> AxisDirections {
    axes.map(|v| v.and_then(|v| unit(apply_vector(m, v))))
}

impl BodyMaterialAxes {
    /// `axes` of `material`, in the frame the body's geometry was made in. `None` when none is known.
    pub fn new(material: &str, axes: AxisDirections) -> Option<Self> {
        let [first, second, third] = axes.map(|v| v.map(<[f64; 3]>::from));
        (first.is_some() || second.is_some() || third.is_some()).then(|| Self { material: material.to_string(), first, second, third })
    }

    /// Its directions, as unit vectors. One a damaged file holds with no length is left out.
    pub fn directions(&self) -> AxisDirections {
        [self.first, self.second, self.third].map(|v| v.and_then(|v| unit(v.into())))
    }

    /// These directions with the frame they are in carried by `m`.
    #[must_use]
    pub fn carried(&self, m: &Mat) -> Option<Self> {
        Self::new(&self.material, turned(m, self.directions()))
    }
}

impl Document {
    /// The directions `body` (by its definition's name) has for the material it is made of now.
    pub fn body_material_axes(&self, body: &str) -> Option<&BodyMaterialAxes> {
        let axes = self.material_axes.get(body)?;
        axes.material.eq_ignore_ascii_case(&self.body_material(body)).then_some(axes)
    }

    /// The directions of the axes of `body`'s material where `body` is: in world coordinates for a
    /// body of the world state. `None` when none were given for its material.
    pub fn material_directions(&self, body: &ModelBody) -> Option<AxisDirections> {
        let axes = turned(&body.support_frame(), self.body_material_axes(body.definition_name())?.directions());
        axes.iter().any(Option::is_some).then_some(axes)
    }

    /// Where the frame `body`'s directions are kept in lies in its component, for a body of the
    /// model state.
    pub fn material_frame(&self, body: &ModelBody) -> Mat {
        match self.model_body_offset(body) {
            Some(offset) => mat_mul(offset, &body.support_frame()),
            None => body.support_frame(),
        }
    }

    /// Give the material `material` of the body `body` these directions, or none, in the
    /// coordinates `frame` takes its geometry to ([`Self::material_frame`], or the
    /// [`ModelBody::support_frame`] of the body in the world state). Whether they could be kept: a
    /// frame that flattens the body has no way back.
    pub fn set_material_directions(&mut self, body: &str, frame: &Mat, material: &str, axes: AxisDirections) -> bool {
        let Some(back) = mat_inverse(frame) else { return false };
        match BodyMaterialAxes::new(material, turned(&back, axes)) {
            Some(axes) => self.material_axes.insert(body.to_string(), axes),
            None => self.material_axes.remove(body),
        };
        true
    }

    /// Keep the directions of the material of `body` as they lie in it once its geometry is made
    /// another way: `was` is its frame before and `now` its frame since
    /// ([`Self::material_frame`]), in the same coordinates.
    pub fn rebase_material_axes(&mut self, body: &str, was: &Mat, now: &Mat) {
        if was == now {
            return;
        }
        let Some(axes) = self.material_axes.get(body) else { return };
        let Some(back) = mat_inverse(now) else { return };
        match axes.carried(&mat_mul(&back, was)) {
            Some(axes) => self.material_axes.insert(body.to_string(), axes),
            None => self.material_axes.remove(body),
        };
    }
}
