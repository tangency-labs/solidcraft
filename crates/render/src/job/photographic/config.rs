//! Configuration and validation for bounded image-space photographic effects.
use super::invalid;
use crate::job::{GPU_PATH_LIMITS, Result};
use serde::Deserialize;

#[derive(Clone, Copy, Debug, PartialEq, solidcraft_derive::SerializeJson, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Flare {
    pub strength: f64,
    /// Relative scene-linear highlight threshold, independent of PNG clipping.
    pub threshold: f64,
    pub ghosts: u32,
    pub halo: f64,
    pub streak: f64,
}

impl Default for Flare {
    fn default() -> Self {
        Self { strength: 0.0, threshold: 1.5, ghosts: 3, halo: 0.25, streak: 0.4 }
    }
}

impl Flare {
    pub fn validate(self) -> Result<()> {
        if !self.strength.is_finite()
            || !(0.0..=2.0).contains(&self.strength)
            || !self.threshold.is_finite()
            || !(0.001..=1e6).contains(&self.threshold)
            || self.ghosts > 4
            || !self.halo.is_finite()
            || !(0.0..=2.0).contains(&self.halo)
            || !self.streak.is_finite()
            || !(0.0..=2.0).contains(&self.streak)
        {
            return Err(invalid("flare needs strength/halo/streak 0..2, threshold 0.001..1000000 and at most four ghosts per source"));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, solidcraft_derive::SerializeJson, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Photographic {
    pub flare: Flare,
    pub chromatic_pixels: f64,
    pub radial_distortion: f64,
    pub soft_focus: f64,
    pub sharpening: f64,
    pub grain: f64,
    pub seed: u32,
}

impl Default for Photographic {
    fn default() -> Self {
        Self { flare: Default::default(), chromatic_pixels: 0.0, radial_distortion: 0.0, soft_focus: 0.0, sharpening: 0.0, grain: 0.0, seed: 0 }
    }
}

impl Photographic {
    pub fn active(self) -> bool {
        self.flare.strength > 0.0
            || self.chromatic_pixels != 0.0
            || self.radial_distortion != 0.0
            || self.soft_focus != 0.0
            || self.sharpening != 0.0
            || self.grain != 0.0
    }

    pub fn is_identity(&self) -> bool {
        !self.active()
    }

    pub fn validate(self) -> Result<()> {
        self.flare.validate()?;
        if !self.chromatic_pixels.is_finite()
            || !(0.0..=12.0).contains(&self.chromatic_pixels)
            || !self.radial_distortion.is_finite()
            || !(-0.3..=0.3).contains(&self.radial_distortion)
            || [self.soft_focus, self.sharpening].iter().any(|v| !v.is_finite() || !(0.0..=1.0).contains(v))
            || !self.grain.is_finite()
            || !(0.0..=0.15).contains(&self.grain)
        {
            return Err(invalid(
                "photographic effects require chromatic offset 0..12 pixels, radial coefficient -0.3..0.3, soft focus/sharpening 0..1 and grain 0..0.15",
            ));
        }
        Ok(())
    }

    pub fn scratch_bytes(self, width: u32, height: u32) -> Result<u64> {
        self.validate()?;
        if !self.active() {
            return Ok(0);
        }
        let count = u64::from(width) * u64::from(height);
        if width == 0
            || height == 0
            || u64::from(width) > GPU_PATH_LIMITS.max_dimension
            || u64::from(height) > GPU_PATH_LIMITS.max_dimension
            || count > GPU_PATH_LIMITS.max_pixels
        {
            return Err(invalid("photographic dimensions exceed the admitted output envelope"));
        }
        count.checked_mul(8).and_then(|n| n.checked_add(16_384)).ok_or_else(|| invalid("photographic scratch size overflow"))
    }
}
