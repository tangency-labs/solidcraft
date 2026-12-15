//! Process looks: the texture each welding process puts on the weld bead, as data the renderer
//! reads ([`look_of`]). The renderer draws the relief as shading and the colour on the bead's own
//! faces; nothing here is geometry.
//!
//! The rules (T214, decided 28 Nov):
//!
//! - A process look is only a texture on top of the bead, never a shape: no collars, fins,
//!   bulges or wavy toes (Q241, Q245). The weld type sets the shape.
//! - Nothing is drawn outside the bead, and there are no spatter dots (Q233).
//! - Every look scales with the weld size (Q233): the numbers here are for a bead face 12 mm
//!   across (a fillet a 6), and [`Look::scaled`] takes them to another size
//!   ([`texture_scale`]).
//! - Tints are weld-blue shades (Q232); laser mixes in real temper colours half and half
//!   (Q238).
//! - A transfer-mode letter on a MIG / MAG number (ISO 4063:2023 Annex A.1: `135-P`) sets that
//!   mode's texture instead (Q256, Q257).
//! - A weld can switch its own texture off ([`crate::weld::WeldSettings::plain_texture`], Q266);
//!   Settings' "Show process texture" switches them all off (Q95, Q167), in the app.
//!
//! The numbers are the decided looks of `render-kit/sections/render-process-looks.py` (`CHOSEN`,
//! `TRANSFER`, with `texture_only()` applied), the one place they were drawn and chosen from.
//!
//! | Rust          | What it is                                                         |
//! |---------------|--------------------------------------------------------------------|
//! | [`look_of`]   | A weld's texture: its process's look, or none                      |
//! | [`Family`]    | The process families with a look, and the ISO 4063 numbers in each |
//! | [`Transfer`]  | The MIG / MAG transfer modes' looks                                |
//! | [`Look`]      | A texture: ripples or the walked cup, knurl, grain, gloss, colour  |
//!
//! # No look
//!
//! Resistance spot, seam and projection welds (2x) keep their own looks (the weld types draw
//! them); hot pressure welding (49x) is plain (Q244); plastics (6x) are not weld processes here
//! (Q240); a number not in [`Family::of`] is plain too. A hybrid (`522+15`) takes its first
//! process's look.

use crate::weld::WeldSettings;

/// The bead face width the looks' numbers are for: a fillet a 6 (legs 8.5) is 12 mm across.
pub const REFERENCE_FACE_MM: f64 = 12.0;

/// How much a look grows on a bead face `face_mm` across (Q233: every look scales with the weld).
#[must_use]
pub fn texture_scale(face_mm: f64) -> f64 {
    face_mm / REFERENCE_FACE_MM
}

/// Weld blue, the bead's colour.
pub const BLUE: [u8; 3] = [0x2f, 0x6f, 0xbf];
/// The slag tint inside the weld-blue family (Q232).
pub const SLAG: [u8; 3] = [0x2c, 0x3e, 0x55];

/// Temper bands across the bead: (distance from the middle, 0 = middle, 1 = toe; colour), in
/// weld-blue shades.
pub const TEMPER_BLUE: &[(f64, [u8; 3])] =
    &[(0.0, [0xd6, 0xe6, 0xf8]), (0.35, [0xa8, 0xcb, 0xf2]), (0.6, [0x4a, 0x90, 0xd9]), (0.8, [0x2f, 0x6f, 0xbf]), (1.0, [0x1f, 0x4f, 0x8f])];
/// Real temper colours: silver, straw, bronze, purple, blue.
pub const TEMPER_REAL: &[(f64, [u8; 3])] = &[
    (0.0, [0xdc, 0xe0, 0xe6]),
    (0.3, [0xe0, 0xc0, 0x70]),
    (0.5, [0xb8, 0x78, 0x48]),
    (0.7, [0x80, 0x50, 0x90]),
    (0.9, [0x4a, 0x70, 0xb8]),
    (1.0, [0x5a, 0x80, 0xa8]),
];
/// Faint weld-blue bands with a faint straw line at each toe (electron beam, Q239 D).
pub const TEMPER_BLUE_FAINT_STRAW_TOES: &[(f64, [u8; 3])] =
    &[(0.0, [0xc4, 0xdb, 0xf5]), (0.6, [0x7f, 0xb0, 0xe8]), (0.85, [0xb0, 0xb8, 0xc8]), (1.0, [0xc8, 0xa8, 0x70])];

/// How the ripples lie on the bead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Weave {
    /// Crescents bowed back by `curve` (mm at the toes).
    Crescent,
    /// Semicircles across the whole bead, a friction shoulder's marks: `curve` is a fraction of
    /// the half width, so it does not scale.
    Arc,
}

/// Ripples along the bead, each a shelf that rises slowly and drops at its stop line.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ripple {
    /// From one ripple to the next along the bead, mm.
    pub pitch: f64,
    /// Relief, mm, drawn as shading.
    pub amp: f64,
    /// How far the ripple bows back at the toes ([`Weave`]).
    pub curve: f64,
    /// How uneven the ripples are, 0 = regular.
    pub irregular: f64,
    /// How sharp each ridge is (the shelf's power).
    pub sharp: f64,
    pub weave: Weave,
    /// How dark the stop line at each ridge's edge is drawn, 0 = none.
    pub lines: f64,
}

impl Ripple {
    const fn new(pitch: f64, amp: f64, curve: f64) -> Self {
        Self { pitch, amp, curve, irregular: 0.0, sharp: 3.0, weave: Weave::Crescent, lines: 0.0 }
    }
}

/// TIG walking the cup (Q231 A): the puddle rocks from toe to toe, its outline at each pause
/// frozen as a ridge, the drops overlapping into a teardrop chain.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cup {
    /// How far the cup moves on per rock, mm.
    pub rock: f64,
    /// Where the puddle pauses each side of the middle, a fraction of the face width.
    pub sway: f64,
    /// The pause's puddle radius, a fraction of the face width (drawn out 1.6 times behind).
    pub radius: f64,
    /// The rim's relief, mm.
    pub amp: f64,
    /// How dark the stop line is drawn.
    pub lines: f64,
}

/// The bead's colour under the texture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Colour {
    /// Weld blue.
    Blue,
    /// Weld blue toward [`SLAG`] by this share.
    Slag(f64),
    /// Temper bands from the middle to the toes; with a second palette mixed in by its share.
    Temper { bands: &'static [(f64, [u8; 3])], mixed: Option<(&'static [(f64, [u8; 3])], f64)> },
}

/// A process's texture on the bead, at [`REFERENCE_FACE_MM`]; lengths in mm.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub ripple: Option<Ripple>,
    pub cup: Option<Cup>,
    /// Square pyramid knurl in rows along the weld, this pitch.
    pub pyramid: Option<f64>,
    /// Hooked (jetted) waves along the weld, explosion's bond.
    pub hooked: bool,
    /// Fine lines along the weld, this pitch.
    pub along: Option<f64>,
    /// Grain: a smoothed noise of this relief.
    pub noise: f64,
    /// Soft uneven swells of this relief (submerged arc's pooled look).
    pub swells: f64,
    /// Specular share, 0 = matt.
    pub gloss: f64,
    pub colour: Colour,
}

const PLAIN: Look =
    Look { ripple: None, cup: None, pyramid: None, hooked: false, along: None, noise: 0.0, swells: 0.0, gloss: 0.35, colour: Colour::Blue };

impl Look {
    /// The look on a bead `k` times the reference size ([`texture_scale`]): every length grows
    /// by `k`; fractions of the face, gloss and colour stay.
    #[must_use]
    pub fn scaled(mut self, k: f64) -> Self {
        if let Some(r) = &mut self.ripple {
            r.pitch *= k;
            r.amp *= k;
            if r.weave == Weave::Crescent {
                r.curve *= k;
            }
        }
        if let Some(c) = &mut self.cup {
            c.rock *= k;
            c.amp *= k;
        }
        self.pyramid = self.pyramid.map(|p| p * k);
        self.along = self.along.map(|p| p * k);
        self.noise *= k;
        self.swells *= k;
        self
    }

    /// The look on a bead face `face_mm` across, as the twelve numbers the viewport's shader
    /// reads (`strip_look` in `viewport.wgsl`): the pattern's kind and its own seven, then the
    /// grain's and the swells' relief, the gloss, and half the face's width. Temper bands are the
    /// seven, sRGB packed as `0xRRGGBB` at even steps from the middle to the toe; `own_colour`
    /// leaves them out (W68: a colour of the user's own replaces the process's tints).
    #[must_use]
    pub fn shader_numbers(&self, face_mm: f64, own_colour: bool) -> [f32; 12] {
        let k = texture_scale(face_mm);
        let look = self.scaled(k);
        let mut kind = [0.0; 8];
        if let Some(r) = look.ripple {
            let arc = r.weave == Weave::Arc;
            kind = [if arc { 2.0 } else { 1.0 }, r.pitch, r.amp, r.curve, r.irregular, r.sharp, r.lines, 0.0];
        } else if let Some(c) = look.cup {
            kind = [3.0, c.rock, c.sway, c.radius, c.amp, c.lines, 0.0, 0.0];
        } else if let Some(pitch) = look.pyramid {
            kind[..2].copy_from_slice(&[4.0, pitch]);
        } else if let Some(pitch) = look.along {
            kind[..2].copy_from_slice(&[5.0, pitch]);
        } else if look.hooked {
            kind[..2].copy_from_slice(&[6.0, HOOKED_PITCH * k]);
        } else if let (Colour::Temper { bands, mixed }, false) = (look.colour, own_colour) {
            kind[0] = 7.0;
            for (i, slot) in kind[1..].iter_mut().enumerate() {
                let at = i as f64 / 6.0;
                let base = band_at(bands, at);
                let [r, g, b] = mixed.map_or(base, |(other, share)| mix(base, band_at(other, at), share)).map(u32::from);
                *slot = f64::from(r << 16 | g << 8 | b);
            }
        }
        let [a, b, c, d, e, f, g, h] = kind;
        [a, b, c, d, e, f, g, h, look.noise, look.swells, look.gloss, face_mm * 0.5].map(|v| v as f32)
    }
}

/// The length of an explosion weld's hooked waves at [`REFERENCE_FACE_MM`].
const HOOKED_PITCH: f64 = 2.4;

/// `a` toward `b` by `share`.
fn mix(a: [u8; 3], b: [u8; 3], share: f64) -> [u8; 3] {
    let [(ar, br), (ag, bg), (ab, bb)] = [(a[0], b[0]), (a[1], b[1]), (a[2], b[2])];
    [(ar, br), (ag, bg), (ab, bb)].map(|(a, b)| (f64::from(a) + (f64::from(b) - f64::from(a)) * share).round() as u8)
}

/// The colour of `bands` at `at`, 0 the middle and 1 the toe.
fn band_at(bands: &[(f64, [u8; 3])], at: f64) -> [u8; 3] {
    for pair in bands.windows(2) {
        if let [(from, a), (to, b)] = pair
            && at <= *to
        {
            return mix(*a, *b, ((at - from) / (to - from)).clamp(0.0, 1.0));
        }
    }
    bands.last().map_or(BLUE, |(_, c)| *c)
}

/// The colour a weld's bead is shown in: the user's own (W68), else weld blue with its process's
/// slag tint.
#[must_use]
pub fn bead_colour(weld: &WeldSettings) -> [u8; 3] {
    weld.bead_colour.unwrap_or_else(|| match look_of(weld).map(|l| l.colour) {
        Some(Colour::Slag(share)) => mix(BLUE, SLAG, share),
        _ => BLUE,
    })
}

/// The process families with a look (T214), each with its decided texture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    /// 13, 131, 133, 135, 138: coarse ripples (Q228 B).
    MigMag,
    /// 114, 132, 136: medium ripples and a slag tint (Q229 A).
    FluxCored,
    /// 11, 111, 112: coarse irregular ripples (Q230 A).
    Stick,
    /// 14, 141-147: walking the cup, medium teardrops (Q231 A).
    Tig,
    /// 15, 151-155: very fine ripples (Q234 B).
    Plasma,
    /// 12, 121, 122, 124-126: pooled swells (Q235 C3).
    SubmergedArc,
    /// 72, 721, 722, 73: coarse shallow ripples (Q236 C).
    Electroslag,
    /// 3, 31, 311-313: wide irregular soft ripples (Q237 A).
    Gas,
    /// 52, 521-523: smooth glossy, temper colours half blue, half real (Q238 B).
    Laser,
    /// 51, 511-513: smooth glossy, faint blue with straw at the toes (Q239 D).
    ElectronBeam,
    /// 42, 421-426 and friction stir 43, 431-435: the shoulder's arcs (Q246 B2, Q247).
    Friction,
    /// 41, 411-414: square pyramid knurl (Q248 A).
    Ultrasonic,
    /// 441: hooked waves (Q249 B).
    Explosion,
    /// 45, 451: satin (Q250 A).
    Diffusion,
    /// 442: fine lines across (Q251 B).
    MagneticPulse,
    /// 48, 481: satin (Q252 D).
    ColdPressure,
    /// 185, 24, 241, 242, 25, 47, 741: rough flash grain (Q253 C).
    UpsetButt,
    /// 27, 742, 743: fine trim lines along (Q254 A).
    HfSeam,
    /// 71: coarse rough cast (Q255 C).
    Thermite,
}

impl Family {
    /// The family of an ISO 4063 number (no variant letter), or none.
    #[must_use]
    pub fn of(number: &str) -> Option<Self> {
        Some(match number {
            "13" | "131" | "133" | "135" | "138" => Self::MigMag,
            "114" | "132" | "136" => Self::FluxCored,
            "11" | "111" | "112" => Self::Stick,
            "14" | "141" | "142" | "143" | "145" | "146" | "147" => Self::Tig,
            "15" | "151" | "152" | "153" | "154" | "155" => Self::Plasma,
            "12" | "121" | "122" | "124" | "125" | "126" => Self::SubmergedArc,
            "72" | "721" | "722" | "73" => Self::Electroslag,
            "3" | "31" | "311" | "312" | "313" => Self::Gas,
            "52" | "521" | "522" | "523" => Self::Laser,
            "51" | "511" | "512" | "513" => Self::ElectronBeam,
            "42" | "421" | "422" | "423" | "424" | "425" | "426" | "43" | "431" | "432" | "433" | "434" | "435" => Self::Friction,
            "41" | "411" | "412" | "413" | "414" => Self::Ultrasonic,
            "441" => Self::Explosion,
            "45" | "451" => Self::Diffusion,
            "442" => Self::MagneticPulse,
            "48" | "481" => Self::ColdPressure,
            "185" | "24" | "241" | "242" | "25" | "47" | "741" => Self::UpsetButt,
            "27" | "742" | "743" => Self::HfSeam,
            "71" => Self::Thermite,
            _ => return None,
        })
    }

    /// The family's look at [`REFERENCE_FACE_MM`].
    #[must_use]
    pub fn look(self) -> Look {
        let satin = Look { noise: 0.008, gloss: 0.25, ..PLAIN };
        match self {
            Self::MigMag => Look { ripple: Some(Ripple::new(2.4, 0.22, 1.6)), ..PLAIN },
            Self::FluxCored => Look { ripple: Some(Ripple::new(1.6, 0.14, 1.4)), gloss: 0.2, colour: Colour::Slag(0.55), ..PLAIN },
            Self::Stick => Look { ripple: Some(Ripple { irregular: 0.35, ..Ripple::new(2.2, 0.22, 1.8) }), ..PLAIN },
            Self::Tig => Look { cup: Some(Cup { rock: 1.6, sway: 0.28, radius: 0.42, amp: 0.22, lines: 0.8 }), gloss: 0.6, ..PLAIN },
            Self::Plasma => Look { ripple: Some(Ripple { sharp: 4.0, ..Ripple::new(0.45, 0.05, 1.4) }), gloss: 0.6, ..PLAIN },
            Self::SubmergedArc => {
                Look { ripple: Some(Ripple { irregular: 0.5, sharp: 1.0, ..Ripple::new(6.0, 0.20, 1.0) }), swells: 0.27, gloss: 0.75, ..PLAIN }
            }
            Self::Electroslag => Look { ripple: Some(Ripple { sharp: 1.5, ..Ripple::new(3.0, 0.08, 0.8) }), ..PLAIN },
            Self::Gas => Look { ripple: Some(Ripple { irregular: 0.4, sharp: 1.5, ..Ripple::new(2.0, 0.12, 1.8) }), gloss: 0.3, ..PLAIN },
            Self::Laser => Look { gloss: 0.75, colour: Colour::Temper { bands: TEMPER_BLUE, mixed: Some((TEMPER_REAL, 0.5)) }, ..PLAIN },
            Self::ElectronBeam => Look { gloss: 0.8, colour: Colour::Temper { bands: TEMPER_BLUE_FAINT_STRAW_TOES, mixed: None }, ..PLAIN },
            Self::Friction => Look { ripple: Some(Ripple { weave: Weave::Arc, lines: 0.9, ..Ripple::new(1.0, 0.15, 1.0) }), gloss: 0.5, ..PLAIN },
            Self::Ultrasonic => Look { pyramid: Some(1.2), ..PLAIN },
            Self::Explosion => Look { hooked: true, gloss: 0.4, ..PLAIN },
            Self::Diffusion | Self::ColdPressure => satin,
            Self::MagneticPulse => Look { ripple: Some(Ripple { sharp: 2.0, ..Ripple::new(0.4, 0.025, 0.0) }), gloss: 0.6, ..PLAIN },
            Self::UpsetButt => Look { noise: 0.03, gloss: 0.2, ..PLAIN },
            Self::HfSeam => Look { along: Some(0.5), gloss: 0.55, ..PLAIN },
            Self::Thermite => Look { noise: 0.09, gloss: 0.12, ..PLAIN },
        }
    }
}

/// ISO 4063:2023 Annex A.1 transfer modes, the variant letter of a MIG / MAG number (Q256, Q257).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transfer {
    /// Buried arc: relatively smooth, subtle ripples.
    B,
    /// Short-circuit (dip): visible, moderately irregular ripples.
    D,
    /// Globular: coarser, irregular surface.
    G,
    /// Spray: smooth, shallow ripples.
    S,
    /// Pulsed: fine, relatively regular ripples.
    P,
}

impl Transfer {
    /// The mode of a variant letter, or none.
    #[must_use]
    pub fn of(letter: &str) -> Option<Self> {
        Some(match letter {
            "B" => Self::B,
            "D" => Self::D,
            "G" => Self::G,
            "S" => Self::S,
            "P" => Self::P,
            _ => return None,
        })
    }

    /// The mode's look at [`REFERENCE_FACE_MM`].
    #[must_use]
    pub fn look(self) -> Look {
        match self {
            Self::B => Look { ripple: Some(Ripple { sharp: 2.0, ..Ripple::new(1.2, 0.05, 1.0) }), gloss: 0.5, ..PLAIN },
            Self::D => Look { ripple: Some(Ripple { irregular: 0.2, ..Ripple::new(1.4, 0.13, 1.4) }), gloss: 0.4, ..PLAIN },
            Self::G => Look { ripple: Some(Ripple { irregular: 0.4, ..Ripple::new(2.2, 0.18, 1.6) }), noise: 0.015, gloss: 0.3, ..PLAIN },
            Self::S => Look { ripple: Some(Ripple { sharp: 1.5, ..Ripple::new(1.0, 0.04, 1.2) }), gloss: 0.6, ..PLAIN },
            Self::P => Look { ripple: Some(Ripple::new(0.7, 0.08, 1.4)), gloss: 0.5, ..PLAIN },
        }
    }
}

/// The look of a saved process (`135`, `131-D`, `522+15`), or none: a hybrid takes its first
/// process's look; a transfer letter on a MIG / MAG number takes its mode's look; any other
/// variant letter keeps the number's look.
#[must_use]
pub fn process_look(process: &str) -> Option<Look> {
    let first = process.split('+').next().unwrap_or(process);
    let (number, variant) = first.split_once('-').map_or((first, None), |(n, v)| (n, Some(v)));
    let family = Family::of(number)?;
    match variant.and_then(Transfer::of) {
        Some(mode) if family == Family::MigMag => Some(mode.look()),
        _ => Some(family.look()),
    }
}

/// The texture `weld` shows at [`REFERENCE_FACE_MM`]: none when it is switched off for this
/// weld or the process has no look.
#[must_use]
pub fn look_of(weld: &WeldSettings) -> Option<Look> {
    if weld.plain_texture {
        return None;
    }
    process_look(weld.process.as_deref()?)
}

#[cfg(test)]
#[path = "weld_process_tests.rs"]
mod tests;
