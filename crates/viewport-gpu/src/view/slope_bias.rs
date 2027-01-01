//! Fixed-function depth bias is measured in raster pixels. The viewport's face, edge and
//! highlight depth ordering is defined in output pixels, like the line widths.
//! A pipeline with a nonzero slope has a variant for each scale ([`super::lazy_pipeline`]).

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) struct Scale(usize);

impl Scale {
    pub const ONE: Self = Self(0);
    /// How many scales there are.
    pub const COUNT: usize = 5;
    const FACTORS: [f32; Self::COUNT] = [1.0, 1.25, 1.5, 1.75, 2.0];

    pub fn factor(self) -> f32 {
        Self::FACTORS[self.0]
    }

    /// Its place among the [`Scale::COUNT`] scales.
    pub fn index(self) -> usize {
        self.0
    }

    /// The smaller of the two raster ratios accounts for integer rounding and the fitted size
    /// when the requested supersample does not fit. The supported supersampling interval is
    /// rounded to the nearest quarter (at most one eighth of a raster pixel of bias).
    /// Keep the original bias at native size and when drawing at a reduced resolution.
    pub fn for_raster(backend: wgpu::Backend, logical: [f32; 2], raster: [u32; 2]) -> Self {
        // Metal already uses twice the slope, including at 2x supersampling. Keep that
        // measured bias until a further increase has been checked on Apple GPUs.
        if backend == wgpu::Backend::Metal {
            return Self::ONE;
        }
        let ratio = (raster[0] as f32 / logical[0].max(1.0)).min(raster[1] as f32 / logical[1].max(1.0));
        Self(((ratio.clamp(1.0, 2.0) - 1.0) * 4.0).round() as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::Scale;

    #[test]
    fn bias_uses_the_fitted_raster_size() {
        let logical = [800.0, 600.0];
        for (raster, factor) in
            [([400, 300], 1.0), ([800, 600], 1.0), ([1000, 750], 1.25), ([1175, 881], 1.5), ([1400, 1050], 1.75), ([1600, 1200], 2.0)]
        {
            for backend in [wgpu::Backend::Dx12, wgpu::Backend::Vulkan] {
                assert_eq!(Scale::for_raster(backend, logical, raster).factor(), factor);
            }
            let metal = Scale::for_raster(wgpu::Backend::Metal, logical, raster);
            assert_eq!(super::super::slope_gain(wgpu::Backend::Metal) * metal.factor(), 2.0);
        }
    }
}
