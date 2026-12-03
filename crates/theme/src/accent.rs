//! A theme's accent, solved: the user picks a hue and a vividness, the theme's own lightness band
//! decides how light, so every pick reads on the theme's surfaces. Meaning colours (error, warning,
//! success, axes, tab accents) are never part of the accent family.
use egui::Color32;

/// The error colour's hue in OKLCH degrees, and how far a chosen hue keeps from it.
const ERROR_HUE: f32 = 29.0;
const ERROR_KEEP_OUT: f32 = 10.0;

/// Which families of tokens an accent drives. A theme that leaves a family out keeps its own colours there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reach(u8);

impl Reach {
    pub const CONTROLS: Reach = Reach(1);
    pub const SELECTION: Reach = Reach(2);
    pub const VIEWPORT: Reach = Reach(4);
    pub const LOGO: Reach = Reach(8);
    pub const ICONS: Reach = Reach(16);
    pub const FILE: Reach = Reach(32);
    pub const ALL: Reach = Reach(63);

    pub fn has(self, family: Reach) -> bool {
        self.0 & family.0 == family.0
    }

    pub fn with(self, family: Reach) -> Reach {
        Reach(self.0 | family.0)
    }

    pub const NONE: Reach = Reach(0);
}

/// How the accent's family is derived from the one accent colour. Bounded numbers only.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AccentRecipe {
    /// How far the panel mixes toward the accent for selected rows; `None`: 0.30 dark, 0.18 light.
    pub soft: Option<f32>,
    /// Lightness step of hover and selection edges, 0..0.2.
    pub edge_lift: f32,
    /// The ink on the accent: `None` picks by contrast, `Some(true)` is always dark, `Some(false)` always light.
    pub dark_on_accent: Option<bool>,
    pub reach: Reach,
    /// The contrast the ink on the soft tint reaches, at least 4.5.
    pub text_floor: f64,
}

impl Default for AccentRecipe {
    fn default() -> Self {
        AccentRecipe { soft: None, edge_lift: 0.10, dark_on_accent: None, reach: Reach::ALL, text_floor: 4.5 }
    }
}

fn to_linear(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn to_gamma(c: f32) -> f32 {
    if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}

/// sRGB (0..1 linear, unclamped) of an OKLCH colour.
fn oklch_linear(l: f32, c: f32, h_deg: f32) -> [f32; 3] {
    let h = h_deg.to_radians();
    let (a, b) = (c * h.cos(), c * h.sin());
    let l_ = l + 0.396_337_78 * a + 0.215_803_76 * b;
    let m_ = l - 0.105_561_346 * a - 0.063_854_17 * b;
    let s_ = l - 0.089_484_18 * a - 1.291_485_5 * b;
    let (l3, m3, s3) = (l_ * l_ * l_, m_ * m_ * m_, s_ * s_ * s_);
    [
        4.076_741_7 * l3 - 3.307_711_6 * m3 + 0.230_969_94 * s3,
        -1.268_438 * l3 + 2.609_757_4 * m3 - 0.341_319_4 * s3,
        -0.004_196_086_3 * l3 - 0.703_418_6 * m3 + 1.707_614_7 * s3,
    ]
}

fn in_gamut(rgb: [f32; 3]) -> bool {
    rgb.iter().all(|c| (-0.000_5..=1.000_5).contains(c))
}

/// The most chroma OKLCH `(l, h)` can have and still be an sRGB colour.
pub fn max_chroma(l: f32, h_deg: f32) -> f32 {
    let (mut low, mut high) = (0.0_f32, 0.4_f32);
    for _ in 0..24 {
        let mid = (low + high) / 2.0;
        if in_gamut(oklch_linear(l, mid, h_deg)) {
            low = mid;
        } else {
            high = mid;
        }
    }
    low
}

/// The sRGB colour of OKLCH `(l, c, h)`, with chroma reduced until it is inside the gamut.
pub fn oklch(l: f32, c: f32, h_deg: f32) -> Color32 {
    let c = c.min(max_chroma(l, h_deg)).max(0.0);
    let rgb = oklch_linear(l.clamp(0.0, 1.0), c, h_deg);
    let [r, g, b] = rgb.map(|v| (to_gamma(v.clamp(0.0, 1.0)) * 255.0).round() as u8);
    Color32::from_rgb(r, g, b)
}

/// OKLCH `(l, c, h)` of an opaque colour; the hue is in degrees.
pub fn to_oklch(color: Color32) -> (f32, f32, f32) {
    let [r, g, b] = [color.r(), color.g(), color.b()].map(|v| to_linear(f32::from(v) / 255.0));
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    let lightness = 0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s;
    let a = 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s;
    let bb = 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s;
    (lightness, a.hypot(bb), bb.atan2(a).to_degrees().rem_euclid(360.0))
}

/// A hue moved out of the error colour's neighbourhood, to its nearer edge.
pub fn keep_off_error(hue: f32) -> f32 {
    let hue = hue.rem_euclid(360.0);
    let away = (hue - ERROR_HUE + 540.0).rem_euclid(360.0) - 180.0;
    if away.abs() >= ERROR_KEEP_OUT { hue } else { (ERROR_HUE + if away < 0.0 { -ERROR_KEEP_OUT } else { ERROR_KEEP_OUT }).rem_euclid(360.0) }
}

/// The accent for `hue` (degrees) at `vividness` (0..=100, percent of the most chroma the gamut
/// allows at the chosen lightness), with a lightness inside `band` that reads as a mark
/// (`floor`, 3:1 by default) on `surface`. The lightness nearest the band's middle that reads wins;
/// when none does, the best one in the band does.
pub fn solve(hue: f32, vividness: f32, band: (f32, f32), surface: Color32, floor: f64) -> Color32 {
    let (low, high) = (band.0.min(band.1).clamp(0.0, 1.0), band.0.max(band.1).clamp(0.0, 1.0));
    let hue = if vividness > 20.0 { keep_off_error(hue) } else { hue.rem_euclid(360.0) };
    let share = (vividness / 100.0).clamp(0.0, 1.0);
    let surface = surface.to_opaque();
    let make = |l: f32| oklch(l, share * max_chroma(l, hue) * 0.9, hue);
    let middle = (low + high) / 2.0;
    let steps = 24;
    let mut best = (f64::MIN, make(middle));
    let mut order: Vec<f32> = (0..=steps).map(|i| low + (high - low) * i as f32 / steps as f32).collect();
    order.sort_by(|a, b| (a - middle).abs().total_cmp(&(b - middle).abs()));
    for l in order {
        let color = make(l);
        let ratio = crate::contrast_ratio(color, surface);
        if ratio >= floor {
            return color;
        }
        if ratio > best.0 {
            best = (ratio, color);
        }
    }
    best.1
}

/// The accent a theme's own colour is, as a hue and a vividness the Custom control can show.
pub fn describe(color: Color32) -> (f32, f32) {
    let (l, c, h) = to_oklch(color);
    let top = max_chroma(l, h) * 0.9;
    (h, if top > 0.0 { (c / top * 100.0).clamp(0.0, 100.0) } else { 0.0 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oklch_round_trips_through_srgb() {
        for rgb in [[0x3b, 0x82, 0xf6], [0x9e, 0xaf, 0xbd], [0x22, 0xc5, 0x5e], [0x80, 0x80, 0x80]] {
            let c = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
            let (l, ch, h) = to_oklch(c);
            let back = oklch(l, ch, h);
            for (a, b) in [(c.r(), back.r()), (c.g(), back.g()), (c.b(), back.b())] {
                assert!(a.abs_diff(b) <= 2, "{c:?} came back as {back:?}");
            }
        }
    }

    /// Every hue at every vividness reads as a mark (3:1) on a dark and a light surface, inside the default bands.
    #[test]
    fn the_solver_reads_on_dark_and_light_surfaces_at_every_corner() {
        for (surface, band) in [(Color32::from_rgb(0x2b, 0x2d, 0x2f), (0.66, 0.84)), (Color32::from_rgb(0xf4, 0xf4, 0xf2), (0.42, 0.60))] {
            for hue in (0..360).step_by(5) {
                for vividness in [0.0, 25.0, 50.0, 75.0, 100.0] {
                    let c = solve(hue as f32, vividness, band, surface, 3.0);
                    let ratio = crate::contrast_ratio(c, surface);
                    assert!(ratio >= 3.0, "hue {hue} vividness {vividness} on {surface:?}: {ratio:.2}:1");
                }
            }
        }
    }

    #[test]
    fn a_hue_keeps_out_of_the_error_neighbourhood() {
        for hue in 0..360 {
            let kept = keep_off_error(hue as f32);
            let away = (kept - ERROR_HUE + 540.0).rem_euclid(360.0) - 180.0;
            assert!(away.abs() >= ERROR_KEEP_OUT - 0.01, "{hue} -> {kept}");
        }
    }

    #[test]
    fn lightness_stays_in_the_band_and_chroma_in_the_gamut() {
        for hue in (0..360).step_by(15) {
            let c = solve(hue as f32, 100.0, (0.66, 0.84), Color32::from_rgb(0x20, 0x20, 0x20), 3.0);
            let (l, ..) = to_oklch(c);
            assert!((0.65..=0.85).contains(&l), "hue {hue}: lightness {l}");
        }
    }
}
