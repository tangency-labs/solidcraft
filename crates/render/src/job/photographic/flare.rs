//! Highlight tile detection and lens flare evaluation for [`PhotographicState`].
use super::{PhotographicState, invalid};
use crate::job::Result;

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Highlight {
    pub(super) position: [f64; 2],
    pub(super) color: [f64; 3],
    pub(super) radiance: f64,
}

impl PhotographicState {
    pub(super) fn detect(&mut self, budget: usize) -> Result<()> {
        let end = self.scanned.saturating_add(budget).min(self.linear.len());
        for index in self.scanned..end {
            if index % 1024 == 0 {
                self.cancel.check()?;
            }
            let sample = self.linear.get(index).ok_or_else(|| invalid("missing photographic source sample"))?;
            if sample.iter().any(|v| !v.is_finite() || *v < 0.0) || sample[3] > 1.0 {
                return Err(invalid("photographic highlight source is nonfinite or has invalid coverage"));
            }
            if sample[3] <= 0.0 {
                continue;
            }
            let rgb: [f64; 3] = std::array::from_fn(|i| f64::from(sample[i]) / f64::from(sample[3]));
            let luminance = rgb[0] * 0.2126 + rgb[1] * 0.7152 + rgb[2] * 0.0722;
            if luminance <= self.options.flare.threshold {
                continue;
            }
            let x = index % self.width;
            let y = index / self.width;
            let tile = (y * 9 / self.height) * 16 + x * 16 / self.width;
            let slot = self.tiles.get_mut(tile).ok_or_else(|| invalid("invalid highlight tile"))?;
            if luminance > slot.radiance {
                let peak = rgb.iter().copied().fold(0.0, f64::max).max(1e-12);
                *slot = Highlight {
                    position: [(x as f64 + 0.5) / self.width as f64, (y as f64 + 0.5) / self.height as f64],
                    color: [rgb[0] / peak, rgb[1] / peak, rgb[2] / peak],
                    radiance: luminance,
                };
            }
        }
        self.scanned = end;
        if end == self.linear.len() {
            for _ in 0..4 {
                let mut best = None;
                for (index, value) in self.tiles.iter().enumerate() {
                    if value.radiance <= 0.0
                        || self
                            .highlights
                            .iter()
                            .take(self.source_count)
                            .any(|old| (old.position[0] - value.position[0]).hypot(old.position[1] - value.position[1]) < 0.09)
                    {
                        continue;
                    }
                    if best.is_none_or(|(_, radiance)| value.radiance > radiance) {
                        best = Some((index, value.radiance));
                    }
                }
                if let Some((index, _)) = best {
                    if let (Some(value), Some(target)) = (self.tiles.get(index), self.highlights.get_mut(self.source_count)) {
                        *target = *value;
                        self.source_count += 1;
                    }
                    if let Some(value) = self.tiles.get_mut(index) {
                        value.radiance = 0.0;
                    }
                }
            }
            self.linear = Vec::new();
            self.ready = true;
        }
        Ok(())
    }

    pub(super) fn flare(&self, position: [f64; 2]) -> [f64; 3] {
        let mut result = [0.0; 3];
        let plan = self.options.flare;
        if plan.strength == 0.0 {
            return result;
        }
        let short = self.width.min(self.height) as f64;
        let aspect = [self.width as f64 / short, self.height as f64 / short];
        for source in self.highlights.iter().take(self.source_count) {
            let excess = (source.radiance - plan.threshold).max(0.0);
            let gain = plan.strength * excess / (excess + plan.threshold + 1.0);
            let dx = (position[0] - source.position[0]) * aspect[0];
            let dy = (position[1] - source.position[1]) * aspect[1];
            let halo = ((dx.hypot(dy) - 0.085) / 0.012).powi(2);
            let streak = (-0.5 * (dy * short / 1.7).powi(2)).exp() / (1.0 + (dx / 0.18).powi(2));
            let strength = plan.halo * (-0.5 * halo).exp() * 0.12 + plan.streak * streak * 0.25;
            for (channel, value) in result.iter_mut().enumerate() {
                *value += source.color[channel] * gain * strength;
            }
            for ghost in 0..plan.ghosts {
                let distance = 0.35 + f64::from(ghost) * 0.55;
                let center = [0.5 + (0.5 - source.position[0]) * distance, 0.5 + (0.5 - source.position[1]) * distance];
                let r = ((position[0] - center[0]) * aspect[0]).hypot((position[1] - center[1]) * aspect[1]) / (0.022 + f64::from(ghost) * 0.009);
                let falloff = (1.0 - (r - 0.72).abs() / 0.35).clamp(0.0, 1.0) * 0.055 + (-r * r * 1.3).exp() * 0.025;
                let tint = match ghost % 3 {
                    0 => [0.4, 0.8, 1.0],
                    1 => [1.0, 0.45, 0.22],
                    _ => [0.4, 1.0, 0.5],
                };
                for channel in 0..3 {
                    result[channel] += source.color[channel] * tint[channel] * gain * falloff;
                }
            }
        }
        result
    }
}
