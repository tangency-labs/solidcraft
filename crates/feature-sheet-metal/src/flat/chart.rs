//! How a panel's parameters flatten: the sheet's rule for where its neutral surface lies
//! through the thickness, and the kernel's map of that surface onto the plane.
//!
//! The rule is the sheet's: a roll is developed at [`ROLL_K`], so the surface that is laid flat
//! is the panel's own moved through the thickness by that much. Laying a plane, a cylinder or a
//! cone flat, carrying a region through the map and following an arc by conics are the
//! kernel's, asked for through the kernel interface (`solidcraft_kernel::developables`).

use std::f64::consts::FRAC_PI_2;

use cad_values::{Region2, Seg2, Vec2};
use solidcraft_kernel::developables::{self as dev, FlatMap, FlatRefusal};

use super::{PanelRefusal, Sheet, Surface};

/// Where a roll's neutral surface lies through the thickness, as a K-factor: at mid-thickness.
/// A roll is formed, not braked, so the rule's K (its press brake's) is not a roll's. DIN 6935
/// puts the neutral fiber k·T/2 from the inside, k = 0.65 + 0.5·lg(R/T) up to 1, which it
/// reaches at R/T = 10^0.7 (about 5): from there on, the radius at which Convert takes a
/// modelled corner for a roll, the fiber lies at T/2. Every roll and rolled cone is developed
/// at that K.
pub(crate) const ROLL_K: f64 = 0.5;

/// From a panel's parameters to its neutral surface laid flat.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Flatten(FlatMap);

impl Flatten {
    /// The map of `surface`'s neutral surface in a sheet of `sheet`'s thickness.
    pub(crate) fn of(surface: &Surface, sheet: &Sheet) -> Result<Flatten, PanelRefusal> {
        let (t, k) = (sheet.thickness, ROLL_K);
        match surface {
            Surface::Plane => Ok(Flatten(FlatMap::Same)),
            &Surface::Cylinder { radius, material_inward } => {
                // The neutral surface lies ROLL_K x T from the inside of the roll.
                let neutral = if material_inward { radius - (1.0 - k) * t } else { radius + k * t };
                if !(radius > 0.0 && neutral > 0.0 && neutral.is_finite()) {
                    return Err(PanelRefusal::RollRadius);
                }
                Ok(Flatten(FlatMap::Roll { radius: neutral }))
            }
            &Surface::Cone { half_angle, material_inward } => {
                if !(half_angle > 0.0 && half_angle < FRAC_PI_2) {
                    return Err(PanelRefusal::ConeHalfAngle);
                }
                // Offset along the normal by h, a cone's apex moves along the axis and every
                // point's distance from it along its ruling changes by h / tan(half angle).
                let h = if material_inward { -(1.0 - k) * t } else { k * t };
                Ok(Flatten(FlatMap::Cone { shift: h / half_angle.tan(), scale: half_angle.sin() }))
            }
        }
    }

    /// The kernel's map.
    pub(crate) fn map(&self) -> &FlatMap {
        &self.0
    }

    /// Where the panel's point of parameters `p` lies in the flat.
    pub(crate) fn point(&self, p: Vec2) -> Vec2 {
        dev::flat_point(&self.0, p)
    }

    /// The parameters of the flat's point `p`; a cone's angle is the one nearest `near`.
    pub(crate) fn param(&self, p: Vec2, near: f64) -> Vec2 {
        dev::flat_param(&self.0, p, near)
    }

    /// The parameter direction `v` at `p`, flattened, as a unit vector.
    pub(crate) fn dir(&self, p: Vec2, v: Vec2) -> Option<Vec2> {
        dev::flat_dir(&self.0, p, v)
    }

    /// The region flattened, and for every segment of each of its loops the index of the
    /// segment of the panel's own loop it came from.
    pub(crate) fn region(&self, r: &Region2) -> Result<(Region2, Vec<Vec<usize>>), PanelRefusal> {
        dev::flat_region(&self.0, r).map_err(|e| match e {
            FlatRefusal::ConeApex => PanelRefusal::ConeApex,
            FlatRefusal::ConeSpiral => PanelRefusal::ConeSpiral,
        })
    }
}

/// The circular arc about `center` from angle `start` through `sweep` as exact conics.
pub(crate) fn arc_as_conics(center: Vec2, radius: f64, start: f64, sweep: f64) -> Vec<Seg2> {
    dev::arc_as_conics(center, radius, start, sweep)
}
