//! Bounded CPU bridge: projected metal data -> ordered masks -> one shared
//! clearcoat -> layered direct and continuation BSDF. No native admission.
#[path = "layered_metallic.rs"]
mod layered_metallic;
use layered_metallic::{Coat, LayeredMetallic, OutsideProfile, Rgb};

#[derive(Clone, Copy)]
struct Finish {
    color: Rgb,
    metallic: f64,
    roughness: f64,
    dielectric_ior: f64,
    coat_weight: f64,
}

#[derive(Clone, Copy)]
struct MaskedLayer {
    color: Rgb,
    metallic: f64,
    roughness: f64,
    mask: f64,
    metal_only: bool,
}

fn mix(a: f64, b: f64, t: f64) -> f64 {
    a * (1. - t) + b * t
}

fn resolve(authored: Finish, map: u8, layers: &[MaskedLayer]) -> Result<Finish, OutsideProfile> {
    if layers.len() > 8 {
        return Err(OutsideProfile);
    }
    let raw = f64::from(map) / 255.;
    let substrate_is_metal = map >= 128;
    let mut surface = Finish {
        metallic: raw,
        ..authored
    };
    for &layer in layers {
        if !(0. ..=1.).contains(&layer.mask)
            || !(0. ..=1.).contains(&layer.metallic)
            || !(0.045..=1.).contains(&layer.roughness)
            || !layer.color.iter().all(|c| (0. ..=1.).contains(c))
        {
            return Err(OutsideProfile);
        }
        if layer.metal_only && !substrate_is_metal {
            continue;
        }
        surface.color = std::array::from_fn(|i| mix(surface.color[i], layer.color[i], layer.mask));
        surface.metallic = mix(surface.metallic, layer.metallic, layer.mask);
        surface.roughness = mix(surface.roughness, layer.roughness, layer.mask);
        surface.coat_weight *= 1. - layer.mask;
    }
    Ok(surface)
}

fn closure(finish: Finish) -> Result<LayeredMetallic, OutsideProfile> {
    LayeredMetallic::new(
        finish.color,
        finish.metallic,
        finish.roughness,
        finish.dielectric_ior,
        Some(Coat::new(finish.coat_weight, 0.24, 1.49)?),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    const BASE: Finish = Finish {
        color: [0.75, 0.35, 0.15],
        metallic: 0.5,
        roughness: 0.46,
        dielectric_ior: 1.52,
        coat_weight: 0.65,
    };
    const WEAR: MaskedLayer = MaskedLayer {
        color: [0.2, 0.6, 0.3],
        metallic: 0.,
        roughness: 0.8,
        mask: 0.65,
        metal_only: true,
    };
    const POLISH: MaskedLayer = MaskedLayer {
        color: [0.6, 0.4, 0.3],
        metallic: 1.,
        roughness: 0.25,
        mask: 0.75,
        metal_only: true,
    };

    #[test]
    fn exact_boundary_and_order_retain_one_coat() {
        let below = resolve(BASE, 127, &[WEAR, POLISH]).unwrap();
        assert_eq!(below.metallic, 127. / 255.);
        assert_eq!(below.color, BASE.color);
        assert_eq!(below.coat_weight, BASE.coat_weight);
        let forward = resolve(BASE, 128, &[WEAR, POLISH]).unwrap();
        let backward = resolve(BASE, 128, &[POLISH, WEAR]).unwrap();
        assert!(forward.metallic > 0.5 && backward.metallic < 0.5);
        assert_eq!(forward.dielectric_ior, BASE.dielectric_ior);
        let expected = 0.65 * (1. - 0.65) * (1. - 0.75);
        assert!((forward.coat_weight - expected).abs() < 1e-14);
        assert!((backward.coat_weight - expected).abs() < 1e-14);
        assert!((closure(forward).unwrap().proposal()[2] - 0.5 * expected).abs() < 1e-14);
    }

    #[test]
    fn clearcoat_is_removed_at_unit_mask_without_changing_transport_basis() {
        let worn = resolve(BASE, 255, &[MaskedLayer { mask: 1., ..WEAR }]).unwrap();
        let coated = closure(worn).unwrap();
        let bare = LayeredMetallic::new(
            worn.color,
            worn.metallic,
            worn.roughness,
            worn.dielectric_ior,
            None,
        )
        .unwrap();
        let v = [0., 0., 1.];
        assert_eq!(coated.proposal(), bare.proposal());
        assert_eq!(
            coated.evaluate(v, v).unwrap().value_cos,
            bare.evaluate(v, v).unwrap().value_cos
        );
    }

    #[test]
    fn continuation_uses_the_same_resolved_finish_pdf_as_direct_evaluation() {
        let v = [0.8, 0., 0.6];
        for byte in [0, 127, 128, 255] {
            for layers in [[WEAR, POLISH], [POLISH, WEAR]] {
                let bsdf = closure(resolve(BASE, byte, &layers).unwrap()).unwrap();
                for i in 0..151 {
                    let variates = [
                        (f64::from(i) + 0.5) / 151.,
                        (f64::from(i * 37 % 151) + 0.5) / 151.,
                        (f64::from(i * 87 % 151) + 0.5) / 151.,
                    ];
                    let Some(draw) = bsdf.sample(v, variates).unwrap() else {
                        continue;
                    };
                    let direct = bsdf.evaluate(v, draw.outgoing).unwrap();
                    assert_eq!(direct.pdf, draw.pdf);
                    for (weight, value) in draw.weight.into_iter().zip(direct.value_cos) {
                        assert!((weight * draw.pdf - value).abs() < 1e-12);
                    }
                }
            }
        }
    }

    #[test]
    fn refuses_unsupported_inputs() {
        assert!(resolve(BASE, 128, &[WEAR; 9]).is_err());
        assert!(
            resolve(
                BASE,
                128,
                &[MaskedLayer {
                    mask: f64::NAN,
                    ..WEAR
                }]
            )
            .is_err()
        );
        assert!(
            resolve(
                BASE,
                128,
                &[MaskedLayer {
                    roughness: 0.02,
                    ..WEAR
                }]
            )
            .is_err()
        );
    }
}
