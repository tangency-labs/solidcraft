//! The starter woods as procedural patterns: each a parameter set of the one pattern model
//! ([`crate::procedural_appearance::Pattern`]), original to this project. Rings about the grain,
//! bent by the log's sweep and by its figure, the dense late growth climbing late in each ring,
//! dark dashes for pores and streaks, broad lighter zones and a fine speckle, under a fibre
//! relief. Illustrative: no measured optical data of any timber.

use crate::procedural_appearance::{Field, Fit, Layer, Pattern, Stop, Warp};

/// What tells one starter wood from another.
struct Wood {
    /// The starter preset's id without `starter.wood.`.
    id: &'static str,
    /// The light growth early in each ring, and the dense, dark band at its end.
    early: [u8; 3],
    late: [u8; 3],
    /// The dark streaks along the grain, and the lighter broad zones.
    streak: [u8; 3],
    light: [u8; 3],
    ring_mm: f64,
    /// How strongly the late growth shows, 0…1.
    contrast: f64,
    /// How far the rings wander, mm.
    figure_mm: f64,
    /// Pore density and how much streak colour shows, 0…1.
    pores: f64,
    streaks: f64,
    /// Roughness of the early and of the late growth.
    roughness: [f64; 2],
    /// What every colour is multiplied by, so the pattern's average is the preset's one colour.
    tone: [f64; 3],
}

#[allow(clippy::too_many_arguments)]
const fn wood(
    id: &'static str,
    early: [u8; 3],
    late: [u8; 3],
    streak: [u8; 3],
    light: [u8; 3],
    ring_mm: f64,
    contrast: f64,
    figure_mm: f64,
    pores: f64,
    streaks: f64,
    roughness: [f64; 2],
    tone: [f64; 3],
) -> Wood {
    Wood { id, early, late, streak, light, ring_mm, contrast, figure_mm, pores, streaks, roughness, tone }
}

const WOODS: &[Wood] = &[
    wood("oak-honey", [196, 148, 88], [144, 96, 50], [124, 84, 46], [222, 180, 118], 3.0, 0.7, 2.5, 0.8, 0.3, [0.34, 0.44], [1.08, 1.10, 1.12]),
    wood("oak-smoked", [106, 84, 64], [60, 44, 32], [46, 34, 26], [132, 106, 82], 3.0, 0.7, 2.5, 0.8, 0.3, [0.36, 0.46], [0.97, 0.98, 0.98]),
    wood("walnut-dark", [112, 70, 44], [70, 43, 29], [56, 36, 27], [142, 92, 56], 4.0, 0.55, 4.5, 0.6, 0.45, [0.30, 0.38], [0.98, 1.04, 1.07]),
    wood(
        "maple-light",
        [228, 200, 150],
        [202, 166, 112],
        [186, 148, 100],
        [242, 220, 176],
        3.5,
        0.3,
        2.0,
        0.1,
        0.2,
        [0.30, 0.38],
        [1.05, 1.04, 1.02],
    ),
    wood("cherry-warm", [176, 104, 66], [136, 74, 44], [110, 58, 36], [202, 134, 88], 3.0, 0.4, 2.5, 0.2, 0.35, [0.30, 0.38], [1.02, 1.03, 1.07]),
    wood("ash-pale", [218, 194, 152], [160, 124, 80], [146, 114, 76], [236, 216, 178], 3.5, 0.75, 2.5, 0.75, 0.2, [0.36, 0.46], [1.07, 1.09, 1.10]),
    wood(
        "birch-cream",
        [230, 208, 164],
        [208, 178, 130],
        [192, 162, 116],
        [244, 228, 190],
        3.0,
        0.3,
        2.0,
        0.1,
        0.2,
        [0.32, 0.40],
        [1.07, 1.07, 1.08],
    ),
    wood("teak-golden", [174, 124, 64], [124, 84, 40], [88, 60, 32], [204, 158, 90], 4.5, 0.5, 3.0, 0.45, 0.5, [0.34, 0.42], [1.07, 1.09, 1.13]),
];

/// The pattern of the starter wood `id` (`walnut-dark`, or the preset's `starter.wood.walnut-dark`).
pub fn pattern(id: &str) -> Option<Pattern> {
    let id = id.strip_prefix("starter.wood.").unwrap_or(id);
    let w = WOODS.iter().find(|w| w.id.eq_ignore_ascii_case(id))?;
    let mix = |a: [f64; 3], b: [f64; 3], t: f64| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t];
    let dim = |c: [f64; 3], k: f64| c.map(|v| v * k);
    let rgb = |c: [f64; 3]| [c[0] * w.tone[0], c[1] * w.tone[1], c[2] * w.tone[2]].map(|v| v.round().clamp(0.0, 255.0) as u8);
    let (early, late, streak, light) = (w.early.map(f64::from), w.late.map(f64::from), w.streak.map(f64::from), w.light.map(f64::from));
    let pale = dim(early, 0.97);
    let dark = dim(mix(early, dim(late, 0.72), 0.6 + 0.4 * w.contrast), 0.97);
    Pattern {
        field: Field::Rings,
        seed: 0,
        period_mm: w.ring_mm,
        edge: 0.8,
        stretch: 30.0,
        jitter: 0.9,
        relief_mm: 0.5,
        fibre_mm: 1.0,
        warps: vec![
            Warp { amount_mm: 2.5 * w.figure_mm, size_mm: 200.0, stretch: 1.5 },
            Warp { amount_mm: 0.7 * w.figure_mm, size_mm: 16.0, stretch: 18.0 },
        ],
        stops: vec![
            Stop { color: rgb(pale), at: 0.0 },
            Stop { color: rgb(mix(pale, dark, 0.3)), at: 0.35 },
            Stop { color: rgb(dark), at: 0.9 },
            Stop { color: rgb(dark), at: 1.0 },
        ],
        layers: vec![
            Layer {
                color: rgb(dim(mix(streak, late, 0.3), 0.73)),
                strength: (0.7 * (0.5 * w.pores + w.streaks)).min(1.0),
                size_mm: 0.6,
                stretch: 18.0,
                cover: 0.14 + 0.12 * w.pores,
            },
            Layer { color: rgb(dim(light, 0.97)), strength: 0.22, size_mm: 28.0, stretch: 25.0, cover: 0.55 },
            Layer { color: rgb(dim(mix(early, late, 0.5), 0.78)), strength: 0.14, size_mm: 0.5, stretch: 3.0, cover: 0.5 },
        ],
        roughness: w.roughness,
        direction: [1.0, 0.0, 0.0],
        scale: 1.0,
        // The grain runs along each body's longest side, its rings about the body's middle.
        fit: Some(Fit::Longest),
        origin_mm: [0.0; 3],
    }
    .checked()
    .ok()
}

#[cfg(test)]
mod tests {
    /// Every starter wood has a pattern the display takes, and they all differ.
    #[test]
    fn every_starter_wood_is_a_valid_pattern_of_its_own() {
        let patterns: Vec<_> = super::WOODS.iter().map(|w| super::pattern(w.id).unwrap_or_else(|| panic!("{}", w.id))).collect();
        for (i, a) in patterns.iter().enumerate() {
            assert_eq!(a.stops.len(), 4);
            assert!(patterns.iter().skip(i + 1).all(|b| a != b), "{}", super::WOODS[i].id);
        }
        assert_eq!(super::pattern("starter.wood.Walnut-Dark"), super::pattern("walnut-dark"));
        assert!(super::pattern("balsa").is_none());
    }
}
