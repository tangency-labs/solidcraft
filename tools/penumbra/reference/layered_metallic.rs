//! CPU reference for an authored, opaque dielectric/conductor mixture under
//! one shared isotropic dielectric clearcoat. It mirrors Penumbra's bounded
//! endpoint formulas; it is not wired to native material admission.
//!
//! Directions are unit vectors in a local +Z shading frame. The evaluator
//! returns f * cos, and the density is the full proposal per steradian.
//! No transmission, anisotropy, measured conductor indices, flakes,
//! compensation LUTs, maps, or opaque edge cases outside the stated profile.
use std::f64::consts::{PI, TAU};

pub type Rgb = [f64; 3];
pub type Vec3 = [f64; 3];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OutsideProfile;

#[derive(Clone, Copy, Debug)]
pub struct Coat {
    weight: f64,
    alpha: f64,
    f0: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct LayeredMetallic {
    color: Rgb,
    metallic: f64,
    alpha: f64,
    dielectric_f0: f64,
    coat: Option<Coat>,
}

#[derive(Clone, Copy, Debug)]
pub struct Evaluation {
    pub value_cos: Rgb,
    pub pdf: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct Scatter {
    pub outgoing: Vec3,
    pub weight: Rgb,
    pub pdf: f64,
}

fn f0(ior: f64) -> f64 {
    ((ior - 1.) / (ior + 1.)).powi(2)
}
fn dot(a: Vec3, b: Vec3) -> f64 {
    a.into_iter().zip(b).map(|(x, y)| x * y).sum()
}
fn unit(v: Vec3) -> bool {
    (dot(v, v) - 1.).abs() <= 1e-10
}
fn normal(v: Vec3) -> Vec3 {
    let n = dot(v, v).sqrt();
    v.map(|x| x / n)
}
fn schlick(f: f64, cos: f64) -> f64 {
    f + (1. - f) * (1. - cos.clamp(0., 1.)).powi(5)
}
fn smith_root(c: f64, a: f64) -> f64 {
    (c * c + (1. - c * c) * a * a).sqrt()
}
fn half(a: Vec3, b: Vec3) -> Vec3 {
    normal(std::array::from_fn(|i| a[i] + b[i]))
}
fn distribution(h: Vec3, a: f64) -> f64 {
    let q = a * h[2].clamp(0., 1.);
    let denom = h[0] * h[0] + h[1] * h[1] + q * q;
    (a / denom).powi(2) / PI
}
fn conductor(v: Vec3, l: Vec3, h: Vec3, color: Rgb, alpha: f64) -> Rgb {
    let (nv, nl) = (v[2].min(1.), l[2].min(1.));
    let scale =
        distribution(h, alpha) * nl / ((nv + smith_root(nv, alpha)) * (nl + smith_root(nl, alpha)));
    let vh = dot(v, h);
    color.map(|x| schlick(x, vh) * scale)
}
fn vndf_pdf(v: Vec3, h: Vec3, alpha: f64) -> f64 {
    let nv = v[2].min(1.);
    distribution(h, alpha) / (2. * (nv + smith_root(nv, alpha)))
}
fn coat_bound(f0: f64, c: f64) -> f64 {
    let c = c.clamp(0., 1.);
    schlick(f0, c / (2. * (1. + (1. - c * c).sqrt())).sqrt())
}
fn radial(z: f64, phi: f64) -> Vec3 {
    let r = (1. - z * z).max(0.).sqrt();
    [r * phi.cos(), r * phi.sin(), z]
}
fn reflect_vndf(v: Vec3, alpha: f64, u: f64, phi: f64) -> Vec3 {
    let w = normal([alpha * v[0], alpha * v[1], v[2]]);
    let q = radial(1. - u * (1. + w[2]), phi);
    let z = (w[2] + q[2]).max(0.);
    let t = [alpha * (w[0] + q[0]), alpha * (w[1] + q[1]), z];
    let h = if dot(t, t) < 1e-20 {
        [0., 0., 1.]
    } else {
        normal(t)
    };
    let twice = 2. * dot(v, h);
    std::array::from_fn(|i| twice * h[i] - v[i])
}

impl Coat {
    pub fn new(weight: f64, roughness: f64, ior: f64) -> Result<Self, OutsideProfile> {
        if !(0. ..=1.).contains(&weight)
            || !(0.045..=1.).contains(&roughness)
            || !(1.01..=2.).contains(&ior)
        {
            return Err(OutsideProfile);
        }
        Ok(Self {
            weight,
            alpha: roughness * roughness,
            f0: f0(ior),
        })
    }
}

impl LayeredMetallic {
    pub fn new(
        color: Rgb,
        metallic: f64,
        roughness: f64,
        dielectric_ior: f64,
        coat: Option<Coat>,
    ) -> Result<Self, OutsideProfile> {
        if !color.into_iter().all(|c| (0. ..=1.).contains(&c))
            || !(0. ..=1.).contains(&metallic)
            || !(0.045..=1.).contains(&roughness)
            || !(1.01..=2.).contains(&dielectric_ior)
        {
            return Err(OutsideProfile);
        }
        Ok(Self {
            color,
            metallic,
            alpha: roughness * roughness,
            dielectric_f0: f0(dielectric_ior),
            coat,
        })
    }

    /// Cosine, substrate VNDF, and coating VNDF proposal weights.
    pub fn proposal(self) -> [f64; 3] {
        let c = self.coat.map_or(0., |c| 0.5 * c.weight);
        let d = (1. - c) * 0.5 * (1. - self.metallic);
        [d, 1. - c - d, c]
    }

    pub fn evaluate(self, view: Vec3, outgoing: Vec3) -> Result<Evaluation, OutsideProfile> {
        if !unit(view) || !unit(outgoing) || view[2] <= 0. {
            return Err(OutsideProfile);
        }
        if outgoing[2] <= 0. {
            return Ok(Evaluation {
                value_cos: [0.; 3],
                pdf: 0.,
            });
        }
        let h = half(view, outgoing);
        let m = self.metallic;
        let f = self.dielectric_f0;
        let diffuse_scale =
            (1. - schlick(f, outgoing[2])) * (1. - schlick(f, view[2])) * outgoing[2] / PI;
        let spec = conductor(view, outgoing, h, [f; 3], self.alpha);
        let metal = conductor(view, outgoing, h, self.color, self.alpha);
        let mut result = std::array::from_fn(|i| {
            (1. - m) * (spec[i] + self.color[i] * diffuse_scale) + m * metal[i]
        });
        let [pd, pm, pc] = self.proposal();
        let mut pdf = pd * outgoing[2] / PI + pm * vndf_pdf(view, h, self.alpha);
        if let Some(c) = self.coat.filter(|c| c.weight > 0.) {
            let ta = 1. - c.weight * coat_bound(c.f0, view[2]);
            let tb = 1. - c.weight * coat_bound(c.f0, outgoing[2]);
            let surface = conductor(view, outgoing, h, [c.f0; 3], c.alpha);
            result = std::array::from_fn(|i| ta * tb * result[i] + c.weight * surface[i]);
            pdf += pc * vndf_pdf(view, h, c.alpha);
        }
        Ok(Evaluation {
            value_cos: result,
            pdf,
        })
    }

    /// Sample once. A direction below the macroscopic horizon is a null
    /// event, not redrawn. Above the horizon use f*cos / the FULL density.
    pub fn sample(self, view: Vec3, variates: [f64; 3]) -> Result<Option<Scatter>, OutsideProfile> {
        if !unit(view) || view[2] <= 0. || !variates.into_iter().all(|u| (0. ..1.).contains(&u)) {
            return Err(OutsideProfile);
        }
        let [which, u, v] = variates;
        let [pd, _, pc] = self.proposal();
        let phi = TAU * v;
        let outgoing = if which < pd {
            radial((1. - u).sqrt(), phi)
        } else if which < 1. - pc {
            reflect_vndf(view, self.alpha, u, phi)
        } else {
            reflect_vndf(view, self.coat.ok_or(OutsideProfile)?.alpha, u, phi)
        };
        let eval = self.evaluate(view, outgoing)?;
        if eval.pdf == 0. {
            return Ok(None);
        }
        Ok(Some(Scatter {
            outgoing,
            pdf: eval.pdf,
            weight: eval.value_cos.map(|v| v / eval.pdf),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const WHITE: Rgb = [1.; 3];
    fn bracket(m: f64, coat: Option<Coat>) -> LayeredMetallic {
        LayeredMetallic::new([0.75, 0.42, 0.18], m, 0.48, 1.52, coat).unwrap()
    }
    fn near(a: Rgb, b: Rgb, atol: f64) {
        for (x, y) in a.into_iter().zip(b) {
            assert!((x - y).abs() <= atol, "{x} vs {y}, tolerance {atol}");
        }
    }
    fn halton(mut n: u32, base: u32) -> f64 {
        let mut p = f64::from(base).recip();
        let mut x = 0.;
        while n > 0 {
            x += f64::from(n % base) * p;
            n /= base;
            p /= f64::from(base);
        }
        x
    }

    #[test]
    fn coat_applied_once_equals_weighted_coated_endpoints_and_pdfs() {
        let c = Coat::new(0.65, 0.32, 1.45).unwrap();
        for (v, l) in [
            ([0., 0., 1.], radial(0.87, 1.1)),
            (radial(0.29, 0.4), radial(0.53, 0.8)),
        ] {
            for coat in [None, Some(c)] {
                let d = bracket(0., coat).evaluate(v, l).unwrap();
                let k = bracket(1., coat).evaluate(v, l).unwrap();
                for m in [0., 0.07, 0.5, 0.94, 1.] {
                    let mix = bracket(m, coat).evaluate(v, l).unwrap();
                    near(
                        mix.value_cos,
                        std::array::from_fn(|i| (1. - m) * d.value_cos[i] + m * k.value_cos[i]),
                        2e-15,
                    );
                    assert!((mix.pdf - (1. - m) * d.pdf - m * k.pdf).abs() < 2e-15);
                }
            }
            let zero = Coat::new(0., 0.35, 1.62).unwrap();
            let a = bracket(0.34, None).evaluate(v, l).unwrap();
            let b = bracket(0.34, Some(zero)).evaluate(v, l).unwrap();
            assert_eq!(a.value_cos, b.value_cos);
            assert_eq!(a.pdf, b.pdf);
        }
    }

    #[test]
    fn samples_match_equal_solid_angle_integral_including_null_events() {
        let coat = Some(Coat::new(0.70, 0.41, 1.5).unwrap());
        for v in [radial(0.95, 0.1), radial(0.30, 1.8)] {
            let material = bracket(0.43, coat);
            let white = LayeredMetallic::new(WHITE, 0.43, 0.48, 1.52, coat).unwrap();
            let mut integral = [0.; 3];
            let mut furnace = 0.;
            let mut density = 0.;
            let (nz, np) = (192, 384);
            for z in 0..nz {
                for p in 0..np {
                    let l = radial(
                        (f64::from(z) + 0.5) / f64::from(nz),
                        TAU * (f64::from(p) + 0.5) / f64::from(np),
                    );
                    let e = material.evaluate(v, l).unwrap();
                    let q = white.evaluate(v, l).unwrap();
                    for i in 0..3 {
                        integral[i] += e.value_cos[i];
                    }
                    furnace += q.value_cos[0];
                    density += e.pdf;
                }
            }
            let norm = TAU / f64::from(nz * np);
            assert!((0. ..=1.0001).contains(&(furnace * norm)));
            let n = 65536;
            let mut measured = [0.; 3];
            let mut accepted = 0;
            for k in 1..=n {
                if let Some(sample) = material
                    .sample(v, [halton(k, 2), halton(k, 3), halton(k, 5)])
                    .unwrap()
                {
                    let e = material.evaluate(v, sample.outgoing).unwrap();
                    assert_eq!(sample.pdf, e.pdf);
                    near(sample.weight.map(|x| x * sample.pdf), e.value_cos, 2e-15);
                    for i in 0..3 {
                        measured[i] += sample.weight[i];
                    }
                    accepted += 1;
                }
            }
            assert!(accepted < n, "below-horizon samples must not be redrawn");
            near(
                measured.map(|x| x / f64::from(n)),
                integral.map(|x| x * norm),
                0.0025,
            );
            assert!((f64::from(accepted) / f64::from(n) - density * norm).abs() < 0.003);
        }
    }

    #[test]
    fn invalid_inputs_and_null_direction_do_not_silently_change_finish() {
        assert!(Coat::new(0.6, 0.2, 1.).is_err());
        assert!(LayeredMetallic::new(WHITE, f64::NAN, 0.3, 1.5, None).is_err());
        assert!(LayeredMetallic::new(WHITE, 0.5, 0.02, 1.5, None).is_err());
        let k = bracket(0.5, None);
        assert!(k.evaluate([0., 0., 2.], [0., 0., 1.]).is_err());
        assert_eq!(
            k.evaluate([0., 0., 1.], [0., 0., -1.]).unwrap().value_cos,
            [0.; 3]
        );
        assert!(k.sample([0., 0., 1.], [1., 0.5, 0.5]).is_err());
    }
}
