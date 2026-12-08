//! Experimental physical material intent. Scalar values are in linear RGB and millimetres.
//! Does not change the default SolidCraft renderer or implement a BSDF.
pub type Rgb = [f64; 3];
pub type Vec3 = [f64; 3];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Brush {
    pub pattern: GrainPattern,
    /// Separation of striations across the projected tangent, in mm.
    pub pitch_mm: f64,
    pub anisotropy: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GrainPattern {
    /// Part-local direction along striations.
    Parallel { direction: Vec3 },
    /// Part-local chuck axis and a point on it. Striae form concentric arcs.
    Turned { axis: Vec3, center_mm: Vec3 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Coat {
    pub weight: f64,
    pub ior: f64,
    pub roughness: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Substrate {
    /// Approximate RGB conductor normal reflectance; not a measured spectrum.
    Metal { f0: Rgb },
    OpaqueDielectric { albedo: Rgb, ior: f64 },
    /// Absorption coefficient excludes surface/Fresnel loss.
    SolidGlass { ior: f64, absorption_per_mm: Rgb },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Material {
    pub substrate: Substrate,
    /// Perceptual roughness. An engine-specific closure maps it to its NDF.
    pub roughness: f64,
    pub brush: Option<Brush>,
    pub coat: Option<Coat>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaterialError {
    InvalidColor,
    InvalidRoughness,
    InvalidIor,
    InvalidAbsorption,
    InvalidDistance,
    InvalidBrush,
    InvalidCoat,
    UnitScaleRequired,
    UnrepresentableTransmission,
}

fn unit(x: f64) -> bool { x.is_finite() && (0.0..=1.0).contains(&x) }
fn ior(x: f64) -> bool { x.is_finite() && (1.0..=3.0).contains(&x) }
fn dot(a: Vec3, b: Vec3) -> f64 { (0..3).map(|i| a[i] * b[i]).sum() }
fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [a[1]*b[2] - a[2]*b[1], a[2]*b[0] - a[0]*b[2], a[0]*b[1] - a[1]*b[0]]
}
fn relative(a: Vec3, b: Vec3) -> Vec3 { std::array::from_fn(|i| a[i] - b[i]) }
fn unit_vector(v: Vec3) -> Option<Vec3> {
    let magnitude = v.into_iter().map(f64::abs).fold(0.0, f64::max);
    if !v.into_iter().all(f64::is_finite) || magnitude == 0.0 { return None; }
    let scaled = v.map(|x| x / magnitude);
    let len = dot(scaled, scaled).sqrt();
    Some(scaled.map(|x| x / len))
}

impl Brush {
    pub fn tangent(self, position_mm: Vec3, surface_normal: Vec3) -> Option<Vec3> {
        let n = unit_vector(surface_normal)?;
        let axis = match self.pattern {
            GrainPattern::Parallel { direction } => unit_vector(direction)?,
            GrainPattern::Turned { axis, center_mm } => {
                let axial = unit_vector(axis)?;
                let from_center = relative(position_mm, center_mm);
                unit_vector(cross(axial, from_center))?
            }
        };
        let h = dot(axis, n);
        let projection = std::array::from_fn(|i| axis[i] - h * n[i]);
        if dot(projection, projection) < 1e-12 { return None; }
        unit_vector(projection)
    }

    /// Coordinates in cycles, measured across striations in part-local mm.
    /// No implicit projection or fallback when the brush axis is normal to the surface.
    pub fn cross_grain_cycles(
        self, position_mm: Vec3, anchor_mm: Vec3, normal: Vec3,
    ) -> Option<f64> {
        if !self.pitch_mm.is_finite() || self.pitch_mm <= 0.0 { return None; }
        let n = unit_vector(normal)?;
        let t = self.tangent(position_mm, n)?;
        let distance = match self.pattern {
            GrainPattern::Parallel { .. } => dot(relative(position_mm, anchor_mm), cross(n, t)),
            GrainPattern::Turned { axis, center_mm } => {
                let radial = cross(unit_vector(axis)?, relative(position_mm, center_mm));
                dot(radial, radial).sqrt()
            }
        };
        let c = distance / self.pitch_mm;
        c.is_finite().then_some(c)
    }
}

impl Material {
    pub fn validate(self) -> Result<Self, MaterialError> {
        if !unit(self.roughness) { return Err(MaterialError::InvalidRoughness); }
        match self.substrate {
            Substrate::Metal { f0 } if !f0.into_iter().all(unit) => return Err(MaterialError::InvalidColor),
            Substrate::OpaqueDielectric { albedo, ior: index } => {
                if !albedo.into_iter().all(unit) { return Err(MaterialError::InvalidColor); }
                if !ior(index) { return Err(MaterialError::InvalidIor); }
            }
            Substrate::SolidGlass { ior: index, absorption_per_mm } => {
                if !ior(index) { return Err(MaterialError::InvalidIor); }
                if !absorption_per_mm.into_iter().all(|v| v.is_finite() && v >= 0.0) {
                    return Err(MaterialError::InvalidAbsorption);
                }
            }
            _ => {}
        }
        if let Some(b) = self.brush {
            let valid = match b.pattern {
                GrainPattern::Parallel { direction } => unit_vector(direction).is_some(),
                GrainPattern::Turned { axis, center_mm } => unit_vector(axis).is_some() && center_mm.into_iter().all(f64::is_finite),
            };
            if !valid || !b.pitch_mm.is_finite()
                || b.pitch_mm <= 0.0 || !unit(b.anisotropy) { return Err(MaterialError::InvalidBrush); }
        }
        if let Some(c) = self.coat {
            if !unit(c.weight) || !ior(c.ior) || !unit(c.roughness) { return Err(MaterialError::InvalidCoat); }
        }
        Ok(self)
    }
}

/// Bulk Beer–Lambert transmittance for the given physical distance.
pub fn bulk_transmittance(sigma_per_mm: Rgb, distance_mm: f64) -> Result<Rgb, MaterialError> {
    if !distance_mm.is_finite() || distance_mm < 0.0 { return Err(MaterialError::InvalidDistance); }
    if !sigma_per_mm.into_iter().all(|s| s.is_finite() && s >= 0.0) { return Err(MaterialError::InvalidAbsorption); }
    Ok(sigma_per_mm.map(|s| (-s * distance_mm).exp()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    BrushedAluminum, TurnedStainlessProxy, BlueAnodizedProxy, MoldedAbs,
    ClearSodaLimeProxy, FrostedSodaLimeProxy, GlazedCeramic,
}

impl Preset {
    pub const ALL: [Self; 7] = [
        Self::BrushedAluminum, Self::TurnedStainlessProxy, Self::BlueAnodizedProxy,
        Self::MoldedAbs, Self::ClearSodaLimeProxy, Self::FrostedSodaLimeProxy, Self::GlazedCeramic,
    ];
    pub fn material(self) -> Material {
        use self::Preset::*;
        use self::Substrate::*;
        let brush = |pitch_mm, anisotropy| Some(Brush {
            pattern: GrainPattern::Parallel { direction: [1.,0.,0.] }, pitch_mm, anisotropy,
        });
        let (substrate, roughness, brush, coat) = match self {
            BrushedAluminum => (Metal { f0: [0.91,0.92,0.92] }, 0.32, brush(0.065,0.62), None),
            TurnedStainlessProxy => (Metal { f0: [0.56,0.57,0.59] }, 0.28, Some(Brush {
                pattern: GrainPattern::Turned { axis: [0.,0.,1.], center_mm: [0.;3] },
                pitch_mm: 0.095, anisotropy: 0.48,
            }), None),
            BlueAnodizedProxy => (Metal { f0: [0.045,0.20,0.47] }, 0.31, brush(0.07,0.32),
                Some(Coat { weight: 1.0, ior: 1.63, roughness: 0.24 })),
            MoldedAbs => (OpaqueDielectric { albedo: [0.055,0.061,0.069], ior: 1.53 }, 0.44, None, None),
            ClearSodaLimeProxy => (SolidGlass { ior: 1.52, absorption_per_mm: [0.002,0.0007,0.0013] }, 0.018, None, None),
            FrostedSodaLimeProxy => (SolidGlass { ior: 1.52, absorption_per_mm: [0.002,0.0007,0.0013] }, 0.36, None, None),
            GlazedCeramic => (OpaqueDielectric { albedo: [0.72,0.69,0.61], ior: 1.5 }, 0.53, None,
                Some(Coat { weight: 0.92, ior: 1.48, roughness: 0.18 })),
        };
        Material { substrate, roughness, brush, coat }
    }
}

/// Typed export subset, not a MaterialX document or a complete OpenPBR node.
/// Caller is responsible for a common linear working-space conversion.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OpenPbrSubset {
    pub base_color: Rgb,
    pub base_metalness: f64,
    pub specular_ior: f64,
    pub specular_roughness: f64,
    pub specular_roughness_anisotropy: f64,
    pub transmission_weight: f64,
    pub transmission_color: Rgb,
    /// Depth in the consuming scene's distance unit, never implicitly mm.
    pub transmission_depth: f64,
    pub geometry_thin_walled: bool,
    pub coat_weight: f64,
    pub coat_ior: f64,
    pub coat_roughness: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportNote {
    RendererClosuresMayDiffer,
    MetalF0IsAnRgbApproximation,
    BrushDirectionAndPitchRequireSeparateGeometryBinding,
    AnisotropyResponseMayDiffer,
    CoatLayeringMayDiffer,
    SolidAbsorptionNeedsMatchingUnitScaleAndOutwardClosedBoundaries,
}

#[derive(Clone, Debug, PartialEq)]
pub struct OpenPbrExport {
    pub values: OpenPbrSubset,
    /// A SolidCraft sidecar. These properties are *not* standard OpenPBR float inputs.
    pub native_brush: Option<Brush>,
    /// Write a matching length unit to the interchange metadata. OpenPBR
    /// consumers otherwise assume cm, not the scaled scene unit.
    pub millimetres_per_transmission_unit: f64,
    pub notes: Vec<ExportNote>,
}

pub fn export_openpbr(material: Material, millimetres_per_scene_unit: f64)
    -> Result<OpenPbrExport, MaterialError>
{
    let m = material.validate()?;
    if !millimetres_per_scene_unit.is_finite() || millimetres_per_scene_unit <= 0.0 {
        return Err(MaterialError::UnitScaleRequired);
    }
    use self::ExportNote::*;
    let mut notes = vec![RendererClosuresMayDiffer];
    let (base_color, metalness, index, weight, color, depth) = match m.substrate {
        Substrate::Metal { f0 } => {
            notes.push(MetalF0IsAnRgbApproximation);
            (f0, 1.0, 1.5, 0.0, [1.;3], 0.0)
        }
        Substrate::OpaqueDielectric { albedo, ior } => (albedo, 0.0, ior, 0.0, [1.;3], 0.0),
        Substrate::SolidGlass { ior, absorption_per_mm } => {
            notes.push(SolidAbsorptionNeedsMatchingUnitScaleAndOutwardClosedBoundaries);
            // Export one mm of tint with matching physical scene length; do not
            // silently encode unrepresentable absorption or depth as zero.
            let color = bulk_transmittance(absorption_per_mm, 1.0)?;
            let depth = 1.0 / millimetres_per_scene_unit;
            if !depth.is_finite() || depth <= 0.0 || color.contains(&0.0) {
                return Err(MaterialError::UnrepresentableTransmission);
            }
            ([1.;3], 0.0, ior, 1.0, color, depth)
        }
    };
    if m.brush.is_some() {
        notes.extend([BrushDirectionAndPitchRequireSeparateGeometryBinding, AnisotropyResponseMayDiffer]);
    }
    if m.coat.is_some() { notes.push(CoatLayeringMayDiffer); }
    let c = m.coat.unwrap_or(Coat { weight: 0.0, ior: 1.6, roughness: 0.0 });
    Ok(OpenPbrExport {
        values: OpenPbrSubset {
            base_color, base_metalness: metalness, specular_ior: index, specular_roughness: m.roughness,
            specular_roughness_anisotropy: m.brush.map_or(0.0, |b| b.anisotropy),
            transmission_weight: weight, transmission_color: color, transmission_depth: depth,
            geometry_thin_walled: false, coat_weight: c.weight, coat_ior: c.ior, coat_roughness: c.roughness,
        },
        native_brush: m.brush, millimetres_per_transmission_unit: millimetres_per_scene_unit, notes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn presets_validate_and_export_explicitly() {
        for p in Preset::ALL {
            let m = p.material().validate().unwrap();
            let e = export_openpbr(m, 1.0).unwrap();
            assert!(e.notes.contains(&ExportNote::RendererClosuresMayDiffer));
            assert_eq!(e.native_brush, m.brush);
            assert!(!e.values.geometry_thin_walled);
            assert_eq!(e.values.specular_roughness, m.roughness);
            if let Some(c) = m.coat {
                assert_eq!(e.values.coat_ior,c.ior);
                assert!(e.notes.contains(&ExportNote::CoatLayeringMayDiffer));
            }
        }
    }
    #[test] fn brush_is_part_local_projected_and_metric() {
        let brush = Brush { pattern: GrainPattern::Parallel { direction: [2.,0.,1.] }, pitch_mm: 0.25, anisotropy: 0.5 };
        let n = [0.,0.,1.];
        assert_eq!(brush.tangent([0.;3], n), Some([1.,0.,0.]));
        assert_eq!(brush.cross_grain_cycles([9.,2.5,4.],[1.,2.,3.], n), Some(2.0));
        assert_eq!(brush.tangent([0.;3], [2.,0.,1.]), None);
        assert_eq!(brush.tangent([0.;3], [f64::NAN,0.,0.]), None);
    }
    #[test] fn turned_grain_uses_chuck_axis_and_real_radius() {
        let b = Brush {
            pattern: GrainPattern::Turned { axis: [0.,0.,1.], center_mm: [3.,4.,5.] },
            pitch_mm: 0.25, anisotropy: 0.5,
        };
        assert_eq!(b.tangent([6.,4.,8.], [0.,0.,1.]), Some([0.,1.,0.]));
        assert_eq!(b.tangent([3.,7.,8.], [0.,0.,1.]), Some([-1.,0.,0.]));
        assert_eq!(b.cross_grain_cycles([6.,4.,8.], [0.;3], [0.,0.,1.]), Some(12.0));
        assert_eq!(b.tangent([3.,4.,8.], [0.,0.,1.]), None);
    }
    #[test] fn absorption_export_respects_world_units() {
        let m = Preset::ClearSodaLimeProxy.material();
        let mm = export_openpbr(m, 1.).unwrap().values;
        let metre = export_openpbr(m, 1000.).unwrap().values;
        assert_eq!(mm.transmission_depth, 1.);
        assert_eq!(metre.transmission_depth, 0.001);
        assert_eq!(mm.transmission_color, metre.transmission_color);
        let Substrate::SolidGlass { absorption_per_mm, .. } = m.substrate else { panic!("expected glass") };
        let direct = bulk_transmittance(absorption_per_mm, 125.).unwrap();
        for (c, a) in mm.transmission_color.into_iter().zip(direct) {
            assert!((c.powf(125.) - a).abs() < 1e-12);
        }
        assert_eq!(bulk_transmittance(absorption_per_mm, 0.).unwrap(), [1.;3]);
    }
    #[test] fn invalid_input_fails_without_silent_clamps() {
        let mut m = Preset::ClearSodaLimeProxy.material();
        m.roughness = f64::NAN;
        assert_eq!(m.validate(), Err(MaterialError::InvalidRoughness));
        m.roughness = 0.1;
        m.substrate = Substrate::SolidGlass { ior: 1.5, absorption_per_mm: [f64::MAX;3] };
        assert_eq!(export_openpbr(m, 1.), Err(MaterialError::UnrepresentableTransmission));
        assert_eq!(export_openpbr(m, 0.), Err(MaterialError::UnitScaleRequired));
        assert_eq!(bulk_transmittance([0.;3], -1.), Err(MaterialError::InvalidDistance));
    }
}
