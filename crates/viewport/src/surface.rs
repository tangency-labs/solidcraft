//! Bounded opaque metallic/roughness surfaces in linear sRGB.
//! This numerical contract does not enable a renderer or persist appearances.

use crate::vec::Vec3Ops;
use std::f64::consts::{PI, TAU};

use cad_values::Vec3;

/// Lowest admitted perceptual roughness. Perfect delta mirrors need another integrator.
pub const MIN_ROUGHNESS: f64 = 0.045;

/// Isotropic GGX/Smith/Schlick with attenuated Lambert diffuse and optional rough metal compensation.
/// Private fields keep every instance finite and bounded; deserializers must use `new`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OpaqueSurface {
    base_color: Vec3,
    metallic: f64,
    roughness: f64,
    dielectric_ior: f64,
    clear_coat: Option<crate::clear_coat::ClearCoat>,
    metal_energy_compensation: bool,
    flakes: Flakes,
}

/// A paint's flakes: authored, or, once a hit has put the point on one, that flake's normal.
/// One slot holds either, so a surface grows by 24 bytes at most.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Flakes {
    None,
    Layer(crate::flakes::FlakeLayer),
    /// Single precision like the GPU; renormalized when read.
    On([f32; 3]),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceError {
    BaseColor,
    Metallic,
    CoatWeight,
    Roughness,
    DielectricIor,
    Direction,
    Radiance,
    FlakeFraction,
    FlakeSize,
    Position,
}

impl std::fmt::Display for SurfaceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::BaseColor => "linear base color channels must be finite and in [0, 1]",
            Self::CoatWeight => "clear-coat weight must be finite and in [0, 1]",
            Self::Metallic => "metallic fraction must be finite and in [0, 1]",
            Self::Roughness => "perceptual roughness must be finite and in [0.045, 1]",
            Self::DielectricIor => "dielectric IOR must be finite and in [1, 3]",
            Self::Direction => "surface directions must be finite and nonzero",
            Self::Radiance => "radiance must be finite and nonnegative",
            Self::FlakeFraction => "flake coverage, spread and depth must be finite and in [0, 1]",
            Self::FlakeSize => "flake size must be finite and in [0.005, 10] mm",
            Self::Position => "surface position must be finite and within the flake pattern's reach",
        })
    }
}
impl std::error::Error for SurfaceError {}

/// Whether the viewport brushes a finish: a metal between polished and blasted (the shader's
/// `brushing` strength is above zero).
pub fn is_brushed(metallic: f64, roughness: f64) -> bool {
    metallic > 0.5 && roughness > 0.18 && roughness < 0.75
}

impl OpaqueSurface {
    /// `base_color` is a linear-sRGB reflectance, never encoded sRGB or an HDR emitter.
    /// IOR is relative to air; it only controls dielectric normal-incidence reflectance.
    pub fn new(base_color: Vec3, metallic: f64, roughness: f64, dielectric_ior: f64) -> Result<Self, SurfaceError> {
        if !base_color.is_finite() || ![base_color.x, base_color.y, base_color.z].into_iter().all(|c| (0.0..=1.0).contains(&c)) {
            return Err(SurfaceError::BaseColor);
        }
        if !metallic.is_finite() || !(0.0..=1.0).contains(&metallic) {
            return Err(SurfaceError::Metallic);
        }
        if !roughness.is_finite() || !(MIN_ROUGHNESS..=1.0).contains(&roughness) {
            return Err(SurfaceError::Roughness);
        }
        if !dielectric_ior.is_finite() || !(1.0..=3.0).contains(&dielectric_ior) {
            return Err(SurfaceError::DielectricIor);
        }
        Ok(Self { base_color, metallic, roughness, dielectric_ior, clear_coat: None, metal_energy_compensation: false, flakes: Flakes::None })
    }

    /// Runtime metallic flakes under the clear coat; never serialized into a document appearance.
    /// The paint shades as its base until [`Self::at`] or [`Self::on_flake`] puts a point on a flake.
    pub fn with_flakes(mut self, flakes: crate::flakes::FlakeLayer) -> Self {
        self.flakes = if flakes.coverage() == 0.0 { Flakes::None } else { Flakes::Layer(flakes) };
        self
    }
    /// The authored flakes. `None` without flakes and once a point is on a flake.
    pub fn flakes(self) -> Option<crate::flakes::FlakeLayer> {
        match self.flakes {
            Flakes::Layer(flakes) => Some(flakes),
            Flakes::None | Flakes::On(_) => None,
        }
    }

    /// Whether the paint has flakes, authored or already resolved to the flake under a point.
    pub fn has_flakes(self) -> bool {
        !matches!(self.flakes, Flakes::None)
    }

    /// This surface at one hit: on a flake it takes the flake's metal and normal, between
    /// flakes and without flakes it is unchanged. `normal` is the shading normal at the hit.
    pub fn at(self, position_mm: Vec3, normal: Vec3) -> Result<Self, SurfaceError> {
        match self.flakes() {
            None => Ok(self),
            Some(flakes) => flakes.at(position_mm, normal)?.map_or(Ok(self), |flake| self.on_flake(flake)),
        }
    }

    /// This surface on the given flake. The base paint covers a deep flake: at depth 1 only
    /// the flake's normal is left. An error for a surface without authored flakes.
    pub fn on_flake(mut self, flake: crate::flakes::Flake) -> Result<Self, SurfaceError> {
        let flakes = self.flakes().ok_or(SurfaceError::FlakeFraction)?;
        if !flake.depth.is_finite() || !(0.0..=1.0).contains(&flake.depth) {
            return Err(SurfaceError::FlakeFraction);
        }
        // Exact at both ends, so a flake on top is the authored metal and a buried one the base.
        let mix = |flake_value: f64, base: f64| {
            if flake.depth == 0.0 {
                flake_value
            } else if flake.depth == 1.0 {
                base
            } else {
                flake_value + (base - flake_value) * flake.depth
            }
        };
        let color = flakes.color();
        self.base_color = Vec3::new(mix(color.x, self.base_color.x), mix(color.y, self.base_color.y), mix(color.z, self.base_color.z));
        self.metallic = mix(flakes.metallic(), self.metallic);
        self.roughness = mix(flakes.roughness(), self.roughness);
        let m = unit_direction(flake.normal)?;
        self.flakes = Flakes::On([m.x as f32, m.y as f32, m.z as f32]);
        Ok(self)
    }

    /// The normal the base lobes turn about: the flake's on a flake, else `normal`.
    /// The clear coat always keeps `normal`.
    pub fn base_normal(self, normal: Vec3) -> Vec3 {
        self.flake_normal().unwrap_or(normal)
    }

    fn flake_normal(self) -> Option<Vec3> {
        match self.flakes {
            Flakes::On([x, y, z]) => unit_direction(Vec3::new(f64::from(x), f64::from(y), f64::from(z))).ok(),
            Flakes::None | Flakes::Layer(_) => None,
        }
    }

    /// Bounded runtime optical finish, matching authored aging's 0.02..1 domain.
    /// The public appearance constructor keeps its historical 0.045 minimum. This
    /// explicit internal route preserves authored values without a clamp, retains
    /// IOR/coat identity and validates every newly supplied component.
    pub fn with_authored_finish(mut self, base_color: Vec3, metallic: f64, roughness: f64) -> Result<Self, SurfaceError> {
        if !base_color.is_finite() || ![base_color.x, base_color.y, base_color.z].into_iter().all(|c| (0.0..=1.0).contains(&c)) {
            return Err(SurfaceError::BaseColor);
        }
        if !metallic.is_finite() || !(0.0..=1.0).contains(&metallic) {
            return Err(SurfaceError::Metallic);
        }
        if !roughness.is_finite() || !(0.02..=1.0).contains(&roughness) {
            return Err(SurfaceError::Roughness);
        }
        self.base_color = base_color;
        self.metallic = metallic;
        self.roughness = roughness;
        Ok(self)
    }

    /// Runtime optical layer; never serialized into a document appearance.
    pub fn with_clear_coat(mut self, coat: crate::clear_coat::ClearCoat) -> Self {
        self.clear_coat = if coat.weight() == 0.0 { None } else { Some(coat) };
        self
    }
    pub fn clear_coat(self) -> Option<crate::clear_coat::ClearCoat> {
        self.clear_coat
    }

    /// Enable the optional reciprocal residual lobe for rough isotropic conductors.
    pub fn with_metal_energy_compensation(mut self, enabled: bool) -> Self {
        self.metal_energy_compensation = enabled;
        self
    }

    /// Whether the residual lobe for rough isotropic conductors is on.
    pub fn metal_energy_compensation(self) -> bool {
        self.metal_energy_compensation
    }

    pub fn base_color(self) -> Vec3 {
        self.base_color
    }
    pub fn metallic(self) -> f64 {
        self.metallic
    }
    pub fn roughness(self) -> f64 {
        self.roughness
    }
    pub fn dielectric_ior(self) -> f64 {
        self.dielectric_ior
    }

    pub fn normal_reflectance(self) -> Vec3 {
        let ratio = (self.dielectric_ior - 1.0) / (self.dielectric_ior + 1.0);
        Vec3::new(ratio * ratio, ratio * ratio, ratio * ratio).lerp(self.base_color, self.metallic)
    }

    /// Schlick approximation with the exact index-matched dielectric limit.
    /// A conductor retains its own grazing response, including in a metal mix.
    pub fn specular_fresnel(self, cosine: f64) -> Vec3 {
        let f0 = self.normal_reflectance();
        let grazing = if self.dielectric_ior == 1.0 { self.metallic } else { 1.0 };
        f0 + (Vec3::new(grazing, grazing, grazing) - f0) * (1.0 - cosine.clamp(0.0, 1.0)).powi(5)
    }

    /// BRDF in inverse steradians. Directions point away from the surface.
    /// No incident radiance, cosine weight, exposure or display transfer is included.
    /// Back-facing/tangent directions return zero; malformed directions are errors.
    pub fn brdf(self, normal: Vec3, view: Vec3, light: Vec3) -> Result<Vec3, SurfaceError> {
        let n = unit_direction(normal)?;
        let v = unit_direction(view)?;
        let l = unit_direction(light)?;
        let nv = n.dot(v).clamp(-1.0, 1.0);
        let nl = n.dot(l).clamp(-1.0, 1.0);
        if nv <= 0.0 || nl <= 0.0 {
            return Ok(Vec3::ZERO);
        }
        let h = unit_direction(v + l)?;
        let nh = n.dot(h).clamp(0.0, 1.0);
        let vh = v.dot(h).clamp(0.0, 1.0);
        let base = match self.flake_normal() {
            None => self.base_lobes(nv, nl, nh, vh),
            Some(m) => {
                // The base lobes turn about the flake's normal. A flake seen or lit from
                // behind returns nothing. The two factors are the flake's foreshortening:
                // with them the flake reflects at most what its own cosine admits, in
                // either direction, so a tilted flake never returns more than it receives.
                let (mv, ml) = (m.dot(v).min(1.0), m.dot(l).min(1.0));
                if mv <= 0.0 || ml <= 0.0 {
                    Vec3::ZERO
                } else {
                    self.base_lobes(mv, ml, m.dot(h).clamp(0.0, 1.0), vh) * ((mv / nv).min(1.0) * (ml / nl).min(1.0))
                }
            }
        };
        Ok(self.clear_coat.map_or(base, |coat| coat.layer(base, nv, nl, nh, vh)))
    }

    /// The diffuse and specular lobes under the coat, from the cosines about their normal.
    fn base_lobes(self, nv: f64, nl: f64, nh: f64, vh: f64) -> Vec3 {
        let alpha = self.roughness * self.roughness;
        let a2 = alpha * alpha;
        // This form avoids subtracting two nearly equal values at nh = 1.
        let d_denom = (1.0 - nh * nh) + nh * nh * a2;
        let distribution = a2 / (PI * d_denom * d_denom);
        // G1 / cos(theta) has a finite grazing limit: no epsilon cosine clamp.
        let visibility = |cos: f64| 2.0 / (cos + (a2 + (1.0 - a2) * cos * cos).sqrt());
        let specular = distribution * 0.25 * visibility(nv) * visibility(nl);
        let fresnel = |cos: f64| self.specular_fresnel(cos);
        let f = fresnel(vh);
        // Symmetric entry/exit attenuation avoids adding a full Lambert substrate
        // to grazing reflection. The separate compensation below applies to conductors.
        let fv = fresnel(nv);
        let fl = fresnel(nl);
        let diffuse = self.base_color * ((1.0 - self.metallic) / PI);
        let mut base = Vec3::new(
            f.x * specular + (1.0 - fv.x) * (1.0 - fl.x) * diffuse.x,
            f.y * specular + (1.0 - fv.y) * (1.0 - fl.y) * diffuse.y,
            f.z * specular + (1.0 - fv.z) * (1.0 - fl.z) * diffuse.z,
        );
        if self.metal_energy_compensation && self.metallic > 0.0 && self.roughness > 0.35 {
            base += metal_multiple_scattering(self.base_color, self.metallic, self.roughness, nv, nl);
        }
        base
    }
}

/// Kulla and Conty's reciprocal residual lobe with the corrected Fresnel factor
/// (SIGGRAPH 2017, appendix). The original fit below is for our separable Smith
/// term, with perceptual roughness r in [0.35, 1]. It approximates 1 - E, where
/// E is the directional hemispherical reflectance with unit Fresnel.
const METAL_LOSS: [[f64; 6]; 8] = [
    [0.266099230744, 0.234143736162, 0.030578608252, -0.006555488201, -0.001408821529, 0.000338338127],
    [0.062815590935, 0.109326249066, -0.000168741912, -0.008651318409, -0.000234806591, 0.000537478808],
    [-0.012483235801, 0.028318374577, 0.005800323841, -0.006920257497, 0.000309127847, 0.000486378250],
    [-0.004382182237, -0.011917917997, 0.008966558426, -0.002826443547, -0.000881066054, 0.000652337664],
    [0.004792378381, -0.005261311499, 0.000874914479, 0.001861663053, -0.001449625147, 0.000284442998],
    [-0.001334206261, 0.003343183987, -0.002951722839, 0.001555479216, -0.000159594280, -0.000303749560],
    [-0.000540498387, 0.000522348781, 0.000261748019, -0.000812746047, 0.000729308912, -0.000316627573],
    [0.000576930968, -0.001089750952, 0.000855587383, -0.000437065280, 0.000037708235, 0.000134962401],
];
// Cosine-weighted moments of T_j(2*sqrt(mu)-1): 4 integral x^3 T_j(2*x-1) dx.
const METAL_LOSS_MOMENTS: [f64; 8] =
    [1.000000000000, 0.600000000000, -0.066666666667, -0.314285714286, -0.219047619048, -0.111111111111, -0.066666666667, -0.046464646465];

fn chebyshev<const N: usize>(coefficients: &[f64; N], x: f64) -> f64 {
    let (mut next, mut after) = (0.0, 0.0);
    for &coefficient in coefficients.iter().skip(1).rev() {
        (next, after) = (coefficient + (2.0 * x) * next - after, next);
    }
    coefficients[0] + x * next - after
}

fn metal_multiple_scattering(color: Vec3, metallic: f64, roughness: f64, nv: f64, nl: f64) -> Vec3 {
    let roughness_coordinate = 2.0 * (roughness - 0.35) / 0.65 - 1.0;
    let mut curve = METAL_LOSS.map(|row| chebyshev(&row, roughness_coordinate));
    // Leave a small margin for fit error so a white conductor does not gain energy.
    curve[0] -= 0.003;
    let mean_loss: f64 = curve.iter().zip(METAL_LOSS_MOMENTS).map(|(c, w)| c * w).sum();
    let view_loss = chebyshev(&curve, 2.0 * nv.sqrt() - 1.0);
    let light_loss = chebyshev(&curve, 2.0 * nl.sqrt() - 1.0);
    let t = ((roughness - 0.35) / 0.1).min(1.0);
    let strength = t * t * (3.0 - 2.0 * t);
    let lobe = metallic * strength * view_loss * light_loss / (PI * mean_loss);
    let escape = 1.0 - mean_loss;
    // Schlick averaged over cosine-weighted microfacet incidence. Every
    // returned photon scatters at least twice and loses tint at each bounce.
    let reflected = |f0: f64| {
        let mean_fresnel = f0 + (1.0 - f0) / 21.0;
        lobe * mean_fresnel * mean_fresnel * escape / (1.0 - mean_fresnel * mean_loss)
    };
    Vec3::new(reflected(color.x), reflected(color.y), reflected(color.z))
}

/// Exact piecewise sRGB decoding of an existing 8-bit color channel ([`solidcraft_color::srgb::decode8`]).
pub use solidcraft_color::srgb::decode8 as srgb8_to_linear;

/// Normalize finite directions without overflow or an arbitrary magnitude threshold.
/// A GGX visible normal (Heitz 2018): the microfacet normal seen from `v` about the normal `n`,
/// for the squared roughness `alpha`, from two uniform variates `u`. [`SurfaceError::Direction`]
/// for a degenerate view, normal or result.
pub fn visible_normal(v: Vec3, n: Vec3, alpha: f64, u: [f64; 2]) -> Result<Vec3, SurfaceError> {
    let tangent = unit_direction(if n.z.abs() < 0.9 { Vec3::Z.cross(n) } else { Vec3::X.cross(n) })?;
    let bitangent = n.cross(tangent);
    let stretched = unit_direction(Vec3::new(alpha * v.dot(tangent), alpha * v.dot(bitangent), v.dot(n)))?;
    let side = if stretched.x == 0.0 && stretched.y == 0.0 { Vec3::X } else { unit_direction(Vec3::new(-stretched.y, stretched.x, 0.0))? };
    let vertical = stretched.cross(side);
    let radius = u[0].sqrt();
    let (sine, cosine) = (TAU * u[1]).sin_cos();
    let x = radius * cosine;
    let mix = 0.5 * (1.0 + stretched.z);
    let y = (1.0 - mix) * (1.0 - x * x).max(0.0).sqrt() + mix * radius * sine;
    let height = (1.0 - x * x - y * y).max(0.0).sqrt();
    let hemisphere = side * x + vertical * y + stretched * height;
    let local = unit_direction(Vec3::new(alpha * hemisphere.x, alpha * hemisphere.y, hemisphere.z.max(0.0)))?;
    unit_direction(tangent * local.x + bitangent * local.y + n * local.z)
}

pub fn unit_direction(v: Vec3) -> Result<Vec3, SurfaceError> {
    if !v.is_finite() {
        return Err(SurfaceError::Direction);
    }
    let scale = v.x.abs().max(v.y.abs()).max(v.z.abs());
    if scale == 0.0 {
        return Err(SurfaceError::Direction);
    }
    let scaled = v / scale;
    Ok(scaled / scaled.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn surface(metallic: f64, roughness: f64, ior: f64) -> OpaqueSurface {
        OpaqueSurface::new(Vec3::new(0.8, 0.5, 0.2), metallic, roughness, ior).unwrap()
    }

    #[test]
    fn admission_rejects_nonfinite_out_of_range_and_delta_mirrors() {
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -0.01, 1.01] {
            assert!(OpaqueSurface::new(Vec3::new(bad, 0.0, 0.0), 0.0, 0.5, 1.5).is_err());
            assert!(OpaqueSurface::new(Vec3::ZERO, bad, 0.5, 1.5).is_err());
        }
        for bad in [f64::NAN, f64::INFINITY, 0.0, MIN_ROUGHNESS - 1e-6, 1.01] {
            assert!(OpaqueSurface::new(Vec3::ZERO, 0.0, bad, 1.5).is_err());
        }
        for bad in [f64::NAN, f64::INFINITY, 0.99, 3.01] {
            assert!(OpaqueSurface::new(Vec3::ZERO, 0.0, 0.5, bad).is_err());
        }
        assert!(OpaqueSurface::new(Vec3::ZERO, 0.0, MIN_ROUGHNESS, 1.0).is_ok());
    }

    #[test]
    fn analytic_normal_incidence_dielectric_and_conductor_limits() {
        let dielectric = surface(0.0, 1.0, 1.5);
        assert!((dielectric.normal_reflectance().x - 0.04).abs() < 1e-14);
        let conductor = surface(1.0, 1.0, 1.5);
        assert_eq!(conductor.normal_reflectance(), conductor.base_color());
        let actual = conductor.brdf(Vec3::Z, Vec3::Z, Vec3::Z).unwrap();
        assert!((actual - conductor.base_color() / (4.0 * PI)).len() < 1e-14);
        let index_matched = surface(0.0, 1.0, 1.0);
        assert!((index_matched.brdf(Vec3::Z, Vec3::Z, Vec3::Z).unwrap() - index_matched.base_color() / PI).len() < 1e-14);
    }

    #[test]
    fn reciprocal_and_finite_at_grazing_and_extreme_direction_scales() {
        for metallic in [0.0, 0.5, 1.0] {
            for roughness in [MIN_ROUGHNESS, 0.5, 1.0] {
                let s = surface(metallic, roughness, 3.0);
                for (v, l) in [
                    (Vec3::new(0.4, 0.1, 1.0), Vec3::new(-0.3, 0.2, 0.8)),
                    (Vec3::new(1.0, 0.0, 1e-300), Vec3::new(-1.0, 0.0, 1e-300)),
                    (Vec3::new(1e308, 1e308, 1e308), Vec3::new(-1e-300, 0.0, 1e-300)),
                ] {
                    let a = s.brdf(Vec3::Z, v, l).unwrap();
                    let b = s.brdf(Vec3::Z, l, v).unwrap();
                    assert!(a.is_finite() && a.x >= 0.0 && a.y >= 0.0 && a.z >= 0.0);
                    assert!((a - b).len() <= 1e-10 * (1.0 + a.len()));
                }
            }
        }
        let s = surface(0.0, 0.5, 1.5);
        assert_eq!(s.brdf(Vec3::Z, Vec3::Z, -Vec3::Z).unwrap(), Vec3::ZERO);
        for bad in [Vec3::ZERO, Vec3::new(f64::NAN, 0.0, 1.0)] {
            assert_eq!(s.brdf(bad, Vec3::Z, Vec3::Z), Err(SurfaceError::Direction));
            assert_eq!(s.brdf(Vec3::Z, bad, Vec3::Z), Err(SurfaceError::Direction));
            assert_eq!(s.brdf(Vec3::Z, Vec3::Z, bad), Err(SurfaceError::Direction));
        }
    }

    #[test]
    fn compensated_rough_metal_white_furnace_is_reciprocal_and_nearly_lossless() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let white = Vec3::new(1.0, 1.0, 1.0);
        const MU: usize = 256;
        const AZIMUTH: usize = 512;
        let grid_mu: Vec<(f64, f64)> = (0..MU)
            .map(|i| {
                let mu = (i as f64 + 0.5) / MU as f64;
                (mu, (1.0 - mu * mu).sqrt())
            })
            .collect();
        let grid_phi: Vec<(f64, f64)> = (0..AZIMUTH)
            .map(|j| {
                let phi = 2.0 * PI * (j as f64 + 0.5) / AZIMUTH as f64;
                (phi.cos(), phi.sin())
            })
            .collect();
        let mut cases = Vec::with_capacity(16);
        for roughness in [0.45, 0.6, 0.8, 1.0] {
            for mu_view in [0.03_f64, 0.18, 0.5, 1.0] {
                cases.push((roughness, mu_view));
            }
        }
        let workers = std::thread::available_parallelism().map_or(1, |n| n.get()).min(cases.len().max(1));
        let next = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..workers {
                let cases = &cases;
                let grid_mu = &grid_mu;
                let grid_phi = &grid_phi;
                let next = &next;
                scope.spawn(move || {
                    let measure = 2.0 * PI / (MU * AZIMUTH) as f64;
                    loop {
                        let idx = next.fetch_add(1, Ordering::Relaxed);
                        let Some(&(roughness, mu_view)) = cases.get(idx) else {
                            break;
                        };
                        let legacy = OpaqueSurface::new(white, 1.0, roughness, 1.5).unwrap();
                        let compensated = legacy.with_metal_energy_compensation(true);
                        let view = Vec3::new((1.0 - mu_view * mu_view).sqrt(), 0.0, mu_view);
                        let light = Vec3::new(0.0, 0.6, 0.8);
                        let f = compensated.brdf(Vec3::Z, view, light).unwrap();
                        assert!((f - compensated.brdf(Vec3::Z, light, view).unwrap()).len() < 1e-12);
                        // Independent uniform midpoint quadrature of the complete BRDF.
                        // The fit integrates azimuth analytically and uses Gauss–Legendre nodes.
                        let (mut uncorrected, mut corrected) = (0.0, 0.0);
                        for &(mu, radius) in grid_mu {
                            for &(cos_phi, sin_phi) in grid_phi {
                                let l = Vec3::new(radius * cos_phi, radius * sin_phi, mu);
                                uncorrected += legacy.brdf(Vec3::Z, view, l).unwrap().x * mu;
                                corrected += compensated.brdf(Vec3::Z, view, l).unwrap().x * mu;
                            }
                        }
                        let legacy_energy = uncorrected * measure;
                        let energy = corrected * measure;
                        assert!((0.989..=1.001).contains(&energy), "roughness {roughness}, view {mu_view}: {energy}");
                        assert!(energy > legacy_energy);
                        if roughness == 1.0 && mu_view == 1.0 {
                            assert!((legacy_energy - (1.0 - 2.0_f64.ln())).abs() < 1e-6);
                        }
                    }
                });
            }
        });
        let copper = surface(1.0, 1.0, 1.5);
        let gain =
            copper.with_metal_energy_compensation(true).brdf(Vec3::Z, Vec3::Z, Vec3::Z).unwrap() - copper.brdf(Vec3::Z, Vec3::Z, Vec3::Z).unwrap();
        assert!(gain.x > gain.y && gain.y > gain.z && gain.z > 0.0);
        for s in [surface(0.0, 1.0, 1.5), surface(1.0, 0.35, 1.5)] {
            assert_eq!(s.brdf(Vec3::Z, Vec3::Z, Vec3::Z), s.with_metal_energy_compensation(true).brdf(Vec3::Z, Vec3::Z, Vec3::Z));
        }
    }

    #[test]
    fn deterministic_hemisphere_reflectance_does_not_create_energy() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        // Midpoint quadrature of f * cos(theta) d(omega), not a universal proof.
        // Roughness >= .25 resolves the lobe on this grid; narrower lobes are not
        // certified by this quadrature. Analytic and finite-input tests are separate.
        const MU: usize = 256;
        const PHI: usize = 256;
        let grid_mu: Vec<(f64, f64)> = (0..MU)
            .map(|i| {
                let mu = (i as f64 + 0.5) / MU as f64;
                (mu, (1.0 - mu * mu).sqrt())
            })
            .collect();
        let grid_phi: Vec<(f64, f64)> = (0..PHI)
            .map(|j| {
                let phi = 2.0 * PI * (j as f64 + 0.5) / PHI as f64;
                (phi.cos(), phi.sin())
            })
            .collect();
        let mut cases = Vec::with_capacity(54);
        for metallic in [0.0, 0.5, 1.0] {
            for roughness in [0.25, 0.5, 1.0] {
                for ior in [1.0, 1.5, 3.0] {
                    for cosine in [0.2_f64, 1.0] {
                        cases.push((metallic, roughness, ior, cosine));
                    }
                }
            }
        }
        let workers = std::thread::available_parallelism().map_or(1, |n| n.get()).min(cases.len().max(1));
        let next = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..workers {
                let cases = &cases;
                let grid_mu = &grid_mu;
                let grid_phi = &grid_phi;
                let next = &next;
                scope.spawn(move || {
                    let scale = 2.0 * PI / (MU * PHI) as f64;
                    loop {
                        let idx = next.fetch_add(1, Ordering::Relaxed);
                        let Some(&(metallic, roughness, ior, cosine)) = cases.get(idx) else {
                            break;
                        };
                        let s = OpaqueSurface::new(Vec3::new(1.0, 1.0, 1.0), metallic, roughness, ior).unwrap();
                        let v = Vec3::new((1.0 - cosine * cosine).sqrt(), 0.0, cosine);
                        let mut energy = Vec3::ZERO;
                        for &(mu, radius) in grid_mu {
                            for &(cos_phi, sin_phi) in grid_phi {
                                energy += s.brdf(Vec3::Z, v, Vec3::new(radius * cos_phi, radius * sin_phi, mu)).unwrap() * mu;
                            }
                        }
                        energy = energy * scale;
                        assert!(energy.is_finite() && energy.x <= 1.025, "m={metallic}, r={roughness}, ior={ior}, nv={cosine}: {energy:?}");
                    }
                });
            }
        });
    }

    #[test]
    fn index_matched_dielectric_is_exact_lambert_at_oblique_and_grazing_angles() {
        let color = Vec3::new(0.75, 0.35, 0.02);
        for roughness in [MIN_ROUGHNESS, 0.25, 1.0] {
            let s = OpaqueSurface::new(color, 0.0, roughness, 1.0).unwrap();
            for cosine in [0.0, 1e-12, 0.02, 0.5, 1.0] {
                assert_eq!(s.specular_fresnel(cosine), Vec3::ZERO);
            }
            for nv in [1e-8_f64, 0.02, 0.5, 1.0] {
                for nl in [1e-8_f64, 0.2, 0.7, 1.0] {
                    let v = Vec3::new((1.0 - nv * nv).sqrt(), 0.0, nv);
                    let l = Vec3::new(0.0, (1.0 - nl * nl).sqrt(), nl);
                    assert!((s.brdf(Vec3::Z, v, l).unwrap() - color / PI).len() < 1e-14);
                }
            }
        }
        for metallic in [0.0, 0.25, 0.5, 1.0] {
            let s = OpaqueSurface::new(color, metallic, 0.5, 1.0).unwrap();
            for c in [0.0_f64, 0.2, 0.9, 1.0] {
                let conductor = color + (Vec3::new(1., 1., 1.) - color) * (1.0 - c).powi(5);
                assert!((s.specular_fresnel(c) - conductor * metallic).len() < 1e-14);
            }
        }
    }
}
