//! Original single-scattering GGX dielectric coat over the opaque surface oracle.
//! The substrate is attenuated at entry and exit; internal inter-layer scattering
//! and refraction of substrate directions are omitted. This is a bounded preview
//! model, not a full layered random walk. See docs/render-clear-coat.md.
use crate::surface::{MIN_ROUGHNESS, OpaqueSurface, SurfaceError, unit_direction};
use crate::vec::Vec3Ops;
use cad_values::Vec3;
use std::f64::consts::PI;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClearCoat {
    weight: f64,
    roughness: f64,
    ior: f64,
}

impl ClearCoat {
    pub fn new(weight: f64, roughness: f64, ior: f64) -> Result<Self, SurfaceError> {
        if !weight.is_finite() || !(0.0..=1.0).contains(&weight) {
            return Err(SurfaceError::CoatWeight);
        }
        if !roughness.is_finite() || !(MIN_ROUGHNESS..=1.0).contains(&roughness) {
            return Err(SurfaceError::Roughness);
        }
        if !ior.is_finite() || !(1.0..=3.0).contains(&ior) {
            return Err(SurfaceError::DielectricIor);
        }
        Ok(Self { weight, roughness, ior })
    }
    pub fn weight(self) -> f64 {
        self.weight
    }
    pub fn roughness(self) -> f64 {
        self.roughness
    }
    pub fn ior(self) -> f64 {
        self.ior
    }
    fn fresnel(self, c: f64) -> f64 {
        if self.ior == 1.0 {
            return 0.0;
        }
        let ratio = (self.ior - 1.0) / (self.ior + 1.0);
        let f0 = ratio * ratio;
        f0 + (1.0 - f0) * (1.0 - c).powi(5)
    }
    /// Upper bound on coat directional reflectance: over the upper hemisphere,
    /// v.h >= nv/sqrt(2*(1+sqrt(1-nv^2))). Schlick decreases with v.h and
    /// the unit-Fresnel single-scattering Smith GGX lobe reflects at most one.
    fn energy_bound(self, cosine: f64) -> f64 {
        self.fresnel(cosine / (2.0 * (1.0 + (1.0 - cosine * cosine).max(0.0).sqrt())).sqrt())
    }
    pub(crate) fn layer(self, base: Vec3, nv: f64, nl: f64, nh: f64, vh: f64) -> Vec3 {
        if self.ior == 1.0 {
            return base;
        }
        let a2 = self.roughness.powi(4);
        let denom = (1.0 - nh * nh) + nh * nh * a2;
        let d = a2 / (PI * denom * denom);
        let visibility = |c: f64| 2.0 / (c + (a2 + (1.0 - a2) * c * c).sqrt());
        let coat = self.weight * self.fresnel(vh) * d * 0.25 * visibility(nv) * visibility(nl);
        let attenuation = (1.0 - self.weight * self.energy_bound(nv)) * (1.0 - self.weight * self.energy_bound(nl));
        base * attenuation + Vec3::new(coat, coat, coat)
    }
}

/// Probabilities of choosing the diffuse, base specular and coat lobes for a continuation
/// sample; they sum to one. The coat takes half its weight. Of the rest, the diffuse lobe
/// takes 0.5 × (1 − metallic): an even split for a dielectric, nothing for a pure metal, whose
/// diffuse response is zero, so it spends every base sample on its specular lobe. The GPU
/// path tracer samples with these and [`surface_pdf`] weights its lobes by them.
pub fn lobe_probabilities(surface: OpaqueSurface) -> [f64; 3] {
    let coat = surface.clear_coat().map_or(0.0, |coat| coat.weight() * 0.5);
    let diffuse = 0.5 * (1.0 - surface.metallic());
    [(1.0 - coat) * diffuse, (1.0 - coat) * (1.0 - diffuse), coat]
}

/// Conditional opaque-lobe PDF, including the coat and base mixture. Rejected
/// below-surface microfacet samples retain their mass; never renormalize them.
pub fn surface_pdf(surface: OpaqueSurface, normal: Vec3, view: Vec3, light: Vec3) -> Result<f64, SurfaceError> {
    let n = unit_direction(normal)?;
    let v = unit_direction(view)?;
    let l = unit_direction(light)?;
    let nl = n.dot(l);
    let nv = n.dot(v).min(1.0);
    if nl <= 0.0 || nv <= 0.0 {
        return Ok(0.0);
    }
    let h = unit_direction(v + l)?;
    let nh = n.dot(h).clamp(0.0, 1.0);
    // Visible normal density times the reflection Jacobian. The view-half
    // cosine cancels, and G1 / nv has a finite grazing limit.
    let ggx = |roughness: f64, nv: f64, nh: f64| {
        let a2 = roughness.powi(4);
        let d = (1.0 - nh * nh) + nh * nh * a2;
        let root = (nv * nv + a2 * (1.0 - nv * nv)).sqrt();
        a2 / (PI * d * d) / (2.0 * (nv + root))
    };
    let [diffuse, specular, coat] = lobe_probabilities(surface);
    // On a flake the base lobes are drawn about the flake's normal; the coat keeps the surface's.
    // A flake seen from behind draws nothing: its share of the samples is lost, never renormalized.
    let flake = surface.base_normal(n);
    let base = if flake == n {
        diffuse * nl / PI + specular * ggx(surface.roughness(), nv, nh)
    } else {
        let m = unit_direction(flake)?;
        let mv = m.dot(v).min(1.0);
        let mh = m.dot(h).min(1.0);
        if mv <= 0.0 {
            0.0
        } else {
            // Visible normals lie above the flake: a half vector below it is never drawn.
            let lobe = if mh <= 0.0 { 0.0 } else { ggx(surface.roughness(), mv, mh) };
            diffuse * m.dot(l).max(0.0) / PI + specular * lobe
        }
    };
    Ok(surface.clear_coat().map_or(base, |layer| base + coat * ggx(layer.roughness(), nv, nh)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn index_matched_coat_does_not_attenuate_or_add_grazing_specular() {
        let base = OpaqueSurface::new(Vec3::new(0.2, 0.5, 0.8), 0.0, 0.3, 1.5).unwrap();
        for roughness in [0.045, 0.5, 1.0] {
            let coat = ClearCoat::new(1.0, roughness, 1.0).unwrap();
            let coated = base.with_clear_coat(coat);
            for nv in [1e-10_f64, 0.02, 0.5, 1.0] {
                let view = Vec3::new((1.0 - nv * nv).sqrt(), 0.0, nv);
                let light = Vec3::new(0.2, 0.3, 0.8);
                assert_eq!(base.brdf(Vec3::Z, view, light).unwrap(), coated.brdf(Vec3::Z, view, light).unwrap());
                assert_eq!(coat.fresnel(nv), 0.0);
                assert_eq!(coat.energy_bound(nv), 0.0);
            }
        }
    }
    #[test]
    fn diffuse_lobe_probability_follows_metallic() {
        let surface = |metallic: f64, weight: f64| {
            OpaqueSurface::new(Vec3::new(0.8, 0.5, 0.2), metallic, 0.5, 1.5).unwrap().with_clear_coat(ClearCoat::new(weight, 0.3, 1.5).unwrap())
        };
        // Metallic 0 keeps the even split; a pure metal never picks the diffuse lobe.
        assert_eq!(lobe_probabilities(surface(0.0, 0.0)), [0.5, 0.5, 0.0]);
        assert_eq!(lobe_probabilities(surface(0.5, 0.0)), [0.25, 0.75, 0.0]);
        assert_eq!(lobe_probabilities(surface(1.0, 0.0)), [0.0, 1.0, 0.0]);
        assert_eq!(lobe_probabilities(surface(0.0, 1.0)), [0.25, 0.25, 0.5]);
        assert_eq!(lobe_probabilities(surface(1.0, 1.0)), [0.0, 0.5, 0.5]);
        for metallic in [0.0, 0.25, 0.5, 0.75, 1.0] {
            for weight in [0.0, 0.4, 1.0] {
                let p = lobe_probabilities(surface(metallic, weight));
                assert!(p.iter().all(|p| (0.0..=1.0).contains(p)) && (p.iter().sum::<f64>() - 1.0).abs() < 1e-15, "{p:?}");
            }
        }
        // A pure metal's density has no diffuse term: back toward the viewer, far from its
        // mirror direction, it falls well below a dielectric's, which keeps the cosine lobe
        // (with the old even split the two would be equal).
        let v = Vec3::new(0.6, 0.0, 0.8);
        let metal = surface_pdf(surface(1.0, 0.0), Vec3::Z, v, v).unwrap();
        let dielectric = surface_pdf(surface(0.0, 0.0), Vec3::Z, v, v).unwrap();
        assert!(metal < 0.5 * dielectric, "{metal} vs {dielectric}");
    }

    /// Sampling and density must describe one distribution. Samples drawn the way the GPU path
    /// tracer draws them (one variate picks the lobe from `lobe_probabilities`) land above the
    /// surface with the probability `surface_pdf` integrates to there. A density that weighted
    /// the lobes differently from the sampler disagrees at grazing views, where a specular
    /// sample often lands below the surface and a diffuse one never does.
    #[test]
    fn surface_pdf_matches_the_lobe_sampler() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        fn radical_inverse(mut i: u32, base: u32) -> f64 {
            let (mut value, mut scale) = (0.0, 1.0 / f64::from(base));
            while i > 0 {
                value += f64::from(i % base) * scale;
                i /= base;
                scale /= f64::from(base);
            }
            value
        }
        const SAMPLES: u32 = 1 << 16;
        const GRID: u32 = 384;

        let samples: Vec<(f64, f64, f64, Vec3)> = (0..SAMPLES)
            .map(|i| {
                let component = (f64::from(i) + 0.5) / f64::from(SAMPLES);
                let x = radical_inverse(i, 2);
                let y = radical_inverse(i, 3);
                let phi = 2.0 * PI * y;
                let diffuse_l = Vec3::new(x.sqrt() * phi.cos(), x.sqrt() * phi.sin(), (1.0 - x).sqrt());
                (component, x, y, diffuse_l)
            })
            .collect();
        let grid_mu: Vec<(f64, f64)> = (0..GRID)
            .map(|i| {
                let mu = (f64::from(i) + 0.5) / f64::from(GRID);
                (mu, (1.0 - mu * mu).sqrt())
            })
            .collect();
        let grid_phi: Vec<(f64, f64)> = (0..GRID)
            .map(|j| {
                let phi = 2.0 * PI * (f64::from(j) + 0.5) / f64::from(GRID);
                (phi.cos(), phi.sin())
            })
            .collect();

        let mut cases = Vec::with_capacity(12);
        for metallic in [0.0, 0.5, 1.0] {
            for weight in [0.0, 1.0] {
                for cosine in [0.2_f64, 0.6] {
                    cases.push((metallic, weight, cosine));
                }
            }
        }
        let workers = std::thread::available_parallelism().map_or(1, |n| n.get()).min(cases.len().max(1));
        let next = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..workers {
                let cases = &cases;
                let samples = &samples;
                let grid_mu = &grid_mu;
                let grid_phi = &grid_phi;
                let next = &next;
                scope.spawn(move || {
                    loop {
                        let idx = next.fetch_add(1, Ordering::Relaxed);
                        let Some(&(metallic, weight, cosine)) = cases.get(idx) else {
                            break;
                        };
                        let surface = OpaqueSurface::new(Vec3::new(0.8, 0.5, 0.2), metallic, 0.5, 1.5)
                            .unwrap()
                            .with_clear_coat(ClearCoat::new(weight, 0.3, 1.5).unwrap());
                        let v = Vec3::new((1.0 - cosine * cosine).sqrt(), 0.0, cosine);
                        let [diffuse, _, coat] = lobe_probabilities(surface);
                        let mut above = 0_u32;
                        for &(component, x, y, diffuse_l) in samples {
                            let l = if component < diffuse {
                                diffuse_l
                            } else {
                                let r = if component >= 1.0 - coat { 0.3_f64 } else { 0.5 };
                                let h = crate::surface::visible_normal(v, Vec3::Z, r * r, [x, y]).unwrap();
                                h * (2.0 * v.dot(h)) - v
                            };
                            above += u32::from(l.z > 0.0);
                        }
                        let sampled = f64::from(above) / f64::from(SAMPLES);
                        let mut integrated = 0.0;
                        for &(mu, r) in grid_mu {
                            for &(cos_phi, sin_phi) in grid_phi {
                                integrated += surface_pdf(surface, Vec3::Z, v, Vec3::new(r * cos_phi, r * sin_phi, mu)).unwrap();
                            }
                        }
                        integrated *= 2.0 * PI / f64::from(GRID * GRID);
                        assert!(
                            (sampled - integrated).abs() < 0.001,
                            "metallic={metallic} coat={weight} nv={cosine}: sampled {sampled}, density integrates to {integrated}"
                        );
                    }
                });
            }
        });
    }

    #[test]
    fn admission_zero_coat_and_reciprocity() {
        for bad in [f64::NAN, f64::INFINITY, -0.1, 1.1] {
            assert!(ClearCoat::new(bad, 0.2, 1.5).is_err());
        }
        for bad in [0.0, 0.044, 1.1, f64::NAN] {
            assert!(ClearCoat::new(1.0, bad, 1.5).is_err());
        }
        for bad in [0.99, 3.01, f64::NAN] {
            assert!(ClearCoat::new(1.0, 0.2, bad).is_err());
        }
        let base = OpaqueSurface::new(Vec3::new(0.01, 0.02, 0.03), 0.0, 0.3, 1.5).unwrap();
        assert_eq!(base, base.with_clear_coat(ClearCoat::new(0.0, 0.1, 1.5).unwrap()));
        let coated = base.with_clear_coat(ClearCoat::new(1.0, 0.12, 1.5).unwrap());
        let v = Vec3::new(0.5, 0.0, 0.8);
        let l = Vec3::new(-0.3, 0.2, 0.6);
        assert!((coated.brdf(Vec3::Z, v, l).unwrap() - coated.brdf(Vec3::Z, l, v).unwrap()).len() < 1e-12);
        assert!(coated.brdf(Vec3::Z, Vec3::Z, Vec3::Z).unwrap().x > base.brdf(Vec3::Z, Vec3::Z, Vec3::Z).unwrap().x);
        // Normal incidence: D=1/(pi*roughness^4), G=1, Fresnel=.04.
        let expected = base.brdf(Vec3::Z, Vec3::Z, Vec3::Z).unwrap() * (1.0 - ClearCoat::new(1.0, 0.12, 1.5).unwrap().energy_bound(1.0)).powi(2)
            + Vec3::new(1.0, 1.0, 1.0) * (0.04 / (4.0 * PI * 0.12_f64.powi(4)));
        assert!((coated.brdf(Vec3::Z, Vec3::Z, Vec3::Z).unwrap() - expected).len() < 1e-10);
    }
    #[test]
    fn layered_white_furnace_and_pdf_quadrature() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        // Deterministic quadrature resolves these lobes; it is not a proof for
        // arbitrary roughness. Narrow coat lobes have separate GPU oracle checks.
        let grid_mu: Vec<(f64, f64)> = (0..256)
            .map(|i| {
                let mu = (f64::from(i) + 0.5) / 256.0;
                (mu, (1.0 - mu * mu).sqrt())
            })
            .collect();
        let grid_phi: Vec<(f64, f64)> = (0..256)
            .map(|j| {
                let phi = 2.0 * PI * (f64::from(j) + 0.5) / 256.0;
                (phi.cos(), phi.sin())
            })
            .collect();
        let mut cases = Vec::with_capacity(12);
        for roughness in [0.25, 0.5, 1.0] {
            for metallic in [0.0, 1.0] {
                for cosine in [0.2_f64, 1.0] {
                    cases.push((roughness, metallic, cosine));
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
                    loop {
                        let idx = next.fetch_add(1, Ordering::Relaxed);
                        let Some(&(roughness, metallic, cosine)) = cases.get(idx) else {
                            break;
                        };
                        let s = OpaqueSurface::new(Vec3::new(1.0, 1.0, 1.0), metallic, 0.5, 1.5)
                            .unwrap()
                            .with_clear_coat(ClearCoat::new(1.0, roughness, 1.5).unwrap());
                        let v = Vec3::new((1.0 - cosine * cosine).sqrt(), 0.0, cosine);
                        let mut energy = 0.0;
                        let mut probability = 0.0;
                        for &(mu, r) in grid_mu {
                            for &(cos_phi, sin_phi) in grid_phi {
                                let l = Vec3::new(r * cos_phi, r * sin_phi, mu);
                                energy += s.brdf(Vec3::Z, v, l).unwrap().x * mu;
                                probability += surface_pdf(s, Vec3::Z, v, l).unwrap();
                            }
                        }
                        energy *= 2.0 * PI / 65536.0;
                        probability *= 2.0 * PI / 65536.0;
                        assert!(energy <= 1.025, "roughness={roughness} metal={metallic} cosine={cosine} energy={energy}");
                        assert!((0.2..=1.005).contains(&probability), "{probability}");
                    }
                });
            }
        });
    }

    #[test]
    fn conservative_bound_and_layer_furnace_include_shiny_bases_and_grazing() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        const COUNT: u32 = 4096;
        let samples: Vec<(f64, f64, Vec3)> = (0..COUNT)
            .map(|i| {
                let x = (f64::from(i) + 0.5) / f64::from(COUNT);
                let phi = 2.0 * PI * f64::from(i.reverse_bits()) / 4294967296.0;
                let diffuse_l = Vec3::new(x.sqrt() * phi.cos(), x.sqrt() * phi.sin(), (1.0 - x).sqrt());
                (x, phi / (2.0 * PI), diffuse_l)
            })
            .collect();

        let mut cases = Vec::with_capacity(432);
        for base_roughness in [0.045, 0.12, 0.5, 1.0] {
            for coat_roughness in [0.12, 0.5, 1.0] {
                for weight in [0.25, 1.0] {
                    for ior in [1.0, 1.5, 3.0] {
                        for cosine in [0.02_f64, 0.2, 1.0] {
                            for metallic in [0.0, 1.0] {
                                cases.push((base_roughness, coat_roughness, weight, ior, cosine, metallic));
                            }
                        }
                    }
                }
            }
        }

        let workers = std::thread::available_parallelism().map_or(1, |n| n.get()).min(cases.len().max(1));
        let next = AtomicUsize::new(0);
        let maximum = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..workers)
                .map(|_| {
                    let cases = &cases;
                    let samples = &samples;
                    let next = &next;
                    scope.spawn(move || {
                        let mut local_max = 0.0_f64;
                        loop {
                            let idx = next.fetch_add(1, Ordering::Relaxed);
                            let Some(&(base_roughness, coat_roughness, weight, ior, cosine, metallic)) = cases.get(idx) else {
                                break;
                            };
                            let coat = ClearCoat::new(weight, coat_roughness, ior).unwrap();
                            let surface = OpaqueSurface::new(Vec3::new(1.0, 1.0, 1.0), metallic, base_roughness, 1.5).unwrap().with_clear_coat(coat);
                            let v = Vec3::new((1.0 - cosine * cosine).sqrt(), 0.0, cosine);
                            let mut energy = 0.0;
                            // Integrate each proposal with its mixture probability.
                            // Visible-normal quadrature resolves sharp lobes, unlike
                            // a uniform hemisphere grid at roughness 0.045.
                            for (component, probability) in lobe_probabilities(surface).into_iter().enumerate() {
                                for &(x, u1, diffuse_l) in samples {
                                    let l = if component == 0 {
                                        diffuse_l
                                    } else {
                                        let r = if component == 1 { base_roughness } else { coat_roughness };
                                        let h = crate::surface::visible_normal(v, Vec3::Z, r * r, [x, u1]).unwrap();
                                        h * (2.0 * v.dot(h)) - v
                                    };
                                    if l.z <= 0.0 {
                                        continue;
                                    }
                                    let h = unit_direction(v + l).unwrap();
                                    assert!(coat.fresnel(v.dot(h).clamp(0.0, 1.0)) <= coat.energy_bound(cosine) + 1e-12);
                                    let pdf = surface_pdf(surface, Vec3::Z, v, l).unwrap();
                                    energy += probability * surface.brdf(Vec3::Z, v, l).unwrap().x * l.z / pdf / f64::from(COUNT);
                                }
                            }
                            local_max = local_max.max(energy);
                            assert!(
                                energy.is_finite() && energy <= 1.003,
                                "base={base_roughness}, coat={coat_roughness}, w={weight}, ior={ior}, nv={cosine}, m={metallic}: {energy}"
                            );
                        }
                        local_max
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).fold(0.0_f64, f64::max)
        });
        eprintln!("maximum conservative layered furnace reflectance: {maximum}");
        for cosine in [0.0, 1e-300, 1e-20, 0.02, 1.0] {
            let bound = ClearCoat::new(1.0, 0.12, 1.5).unwrap().energy_bound(cosine);
            assert!(bound.is_finite() && (0.0..=1.0).contains(&bound));
        }
    }
}
