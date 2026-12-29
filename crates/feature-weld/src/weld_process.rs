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
//!   ([`texture_scale`]). Past the widest single pass ([`SINGLE_PASS_FACE_MM`]) a process that
//!   lays passes shows several side by side, each with the whole look ([`runs_across`]); the
//!   others' looks grow on, slower.
//! - Tints are weld-blue shades (Q232); laser mixes in real temper colours half and half
//!   (Q238).
//! - A transfer-mode letter on a MIG / MAG number (ISO 4063:2023 Annex A.1: `135-P`) sets that
//!   mode's texture instead (Q256, Q257).
//! - A weld can switch its own texture off ([`crate::weld::WeldSettings::plain_texture`], Q266);
//!   Settings' "Show process texture" switches them all off (Q95, Q167), in the app.
//!
//! The numbers are the decided looks of `render-kit/sections/render-process-looks.py` (`CHOSEN`,
//! `TRANSFER`, with `texture_only()` applied); those of the resistance seam and the stud, the
//! grains and the toned down beam colours (15 Dec) of `render-kit/bead_look_options.py`.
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
//! Resistance spot and projection welds (21, 23) keep their own looks (the weld types draw them); hot pressure welding (49x) is plain (Q244); plastics (6x) are not weld processes here
//! (Q240); a number not in [`Family::of`] is plain too. A hybrid (`522+15`) takes its first
//! process's look.

use crate::weld::WeldSettings;
use cad_geom::det::DetMath;

/// The bead face width the looks' numbers are for: a fillet a 6 (legs 8.5) is 12 mm across.
pub const REFERENCE_FACE_MM: f64 = 12.0;

/// The widest layer one pass lays; a wider one is split into passes side by side: AWS
/// D1.1/D1.1M:2025 Tables 5.2 to 5.4, Single Pass Layer Width, 5/8 in [16 mm] (flat, horizontal
/// and overhead; vertical up to 25 mm).
pub const SINGLE_PASS_FACE_MM: f64 = 16.0;

/// How wide a pass of a split layer is about: the filler standards' test welds lay two a layer (ISO
/// 14341:2020 Table 6A, ISO 2560:2020 Table 9) in a groove some 16 to 23 mm wide, so 8 to 12 mm.
pub const PASS_FACE_MM: f64 = 10.0;

/// How many passes lie side by side on a bead face `face_mm` across, for a look that shows them.
#[must_use]
pub fn runs_across(face_mm: f64) -> f64 {
    if face_mm > SINGLE_PASS_FACE_MM { (face_mm / PASS_FACE_MM).round().max(2.0) } else { 1.0 }
}

/// How fast the looks grow past [`SINGLE_PASS_FACE_MM`]: between not at all (fine lines lost on a
/// wide bead) and in step with it (ripples as long as a hand is wide). As in `bead_texture` (crates/viewport-gpu).
const WIDE_GROWTH: f64 = 0.75;

/// How much a look grows on a bead face `face_mm` across (Q233: every look scales with the weld;
/// slower past [`SINGLE_PASS_FACE_MM`]).
#[must_use]
pub fn texture_scale(face_mm: f64) -> f64 {
    let wide = (face_mm / SINGLE_PASS_FACE_MM).max(1.0).det_powf(WIDE_GROWTH);
    face_mm.min(SINGLE_PASS_FACE_MM) * wide / REFERENCE_FACE_MM
}

/// Weld blue, the bead's colour.
pub const BLUE: [u8; 3] = [0x2f, 0x6f, 0xbf];
/// The slag tint inside the weld-blue family (Q232).
pub const SLAG: [u8; 3] = [0x2c, 0x3e, 0x55];

/// Temper bands across the bead: (distance from the middle, 0 = middle, 1 = toe; colour), in
/// weld-blue shades. The middle of every set of bands is toned toward a mid blue: a near-white one
/// glares on a large weld.
#[rustfmt::skip]
pub const TEMPER_BLUE: &[(f64, [u8; 3])] = &[(0.0, [0x6d, 0x9b, 0xd1]), (0.35, [0x8a, 0xb4, 0xe3]), (0.6, [0x4a, 0x90, 0xd9]), (0.8, [0x2f, 0x6f, 0xbf]), (1.0, [0x1f, 0x4f, 0x8f])];
/// Real temper colours: silver, straw, bronze, purple, blue.
#[rustfmt::skip]
pub const TEMPER_REAL: &[(f64, [u8; 3])] = &[(0.0, [0x6e, 0x99, 0xcc]), (0.3, [0xa7, 0xa8, 0x8f]), (0.5, [0xaa, 0x79, 0x57]), (0.7, [0x80, 0x50, 0x90]), (0.9, [0x4a, 0x70, 0xb8]), (1.0, [0x5a, 0x80, 0xa8])];
/// Faint weld-blue bands with a straw line just inside each toe (electron beam, Q239 D).
#[rustfmt::skip]
pub const TEMPER_BLUE_FAINT_STRAW_TOES: &[(f64, [u8; 3])] = &[(0.0, [0x68, 0x98, 0xd0]), (0.48, [0x7f, 0xb0, 0xe8]), (0.64, [0xb0, 0xb8, 0xc8]), (0.8, [0xd0, 0xac, 0x68]), (0.9, [0xc0, 0xa4, 0x78]), (1.0, [0x6c, 0x8c, 0xb4])];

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

/// Rough grain of three sizes, its hollows darker.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grain {
    /// The middle size's cells, mm.
    pub cell: f64,
    /// Relief, mm.
    pub relief: f64,
    /// How dark the hollows are, 0 = not.
    pub pits: f64,
}

/// Flutes pressed outward across the bead, a dark line between them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Flutes {
    /// From one to the next along the bead, mm.
    pub pitch: f64,
    /// Relief, mm.
    pub amp: f64,
}

/// The outline of a tack's puddles and how the ripples lie in them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Puddle {
    /// Round, with rings round a crater.
    Round,
    /// A drop: round in front, its tail drawn out behind, the rings as the outline.
    Tear,
    /// Round, its ripples crowded to the front and open behind, the middle smooth: no crater.
    Leaning,
}

/// A tack's puddles: one with a crater on a short tack, more of them on a longer one
/// ([`tack_puddles`]), each over the one before and with rings of its own, the crater on the last,
/// where the arc stops.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Puddles {
    pub form: Puddle,
    /// From one ring to the next, mm.
    pub pitch: f64,
    /// The rings' relief, mm.
    pub amp: f64,
    /// How uneven the rings and the puddles are, 0 = round.
    pub rough: f64,
    /// The crater's radius, a share of its puddle's; of a leaning one, its smooth middle's.
    pub crater: f64,
    /// How dark the rings' lines are drawn.
    pub lines: f64,
    /// How much longer a tack is for each puddle more, a share of its width.
    pub step: f64,
}

/// How many puddles a tack `length_mm` long and `width_mm` wide shows: one where it is about as
/// long as wide, and one more for each `step` of its width it is longer.
#[must_use]
pub fn tack_puddles(length_mm: f64, width_mm: f64, step: f64) -> f64 {
    let more = ((length_mm - width_mm) / (step * width_mm)).round();
    if more.is_finite() { more.clamp(0.0, 23.0) + 1.0 } else { 1.0 }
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
    /// Rough grain, the whole of the look.
    pub grain: Option<Grain>,
    pub flutes: Option<Flutes>,
    pub puddles: Option<Puddles>,
    /// Faint grain over the pattern: a smoothed noise of this relief.
    pub noise: f64,
    /// Soft uneven swells of this relief (submerged arc's pooled look).
    pub swells: f64,
    /// Specular share, 0 = matt.
    pub gloss: f64,
    pub colour: Colour,
    /// Laid in passes: a wide bead shows several side by side ([`runs_across`]).
    pub passes: bool,
}

const PLAIN: Look = Look {
    ripple: None,
    cup: None,
    pyramid: None,
    hooked: false,
    along: None,
    grain: None,
    flutes: None,
    puddles: None,
    noise: 0.0,
    swells: 0.0,
    gloss: 0.35,
    colour: Colour::Blue,
    passes: false,
};
/// What the Weld Check view hatches a bead past a limit with: dark lines crossing over its red, so that it does not
/// rest on its colour alone.
pub const CHECK_FAULT: Look = Look { pyramid: Some(2.0), ..PLAIN };
/// [`PLAIN`] of a process that lays passes.
const PASS: Look = Look { passes: true, ..PLAIN };

impl Look {
    /// The look with every length `k` times as long ([`texture_scale`]); fractions of the face,
    /// gloss and colour stay.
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
        if let Some(g) = &mut self.grain {
            g.cell *= k;
            g.relief *= k;
        }
        if let Some(f) = &mut self.flutes {
            f.pitch *= k;
            f.amp *= k;
        }
        if let Some(p) = &mut self.puddles {
            p.pitch *= k;
            p.amp *= k;
        }
        self.pyramid = self.pyramid.map(|p| p * k);
        self.along = self.along.map(|p| p * k);
        self.noise *= k;
        self.swells *= k;
        self
    }

    /// The look on a bead face `face_mm` across (a tack's `length_mm` long), as the twelve numbers the viewport bakes
    /// its texture from (`bead_texture` in crates/viewport-gpu): the pattern's kind and its own seven, then the
    /// grain's and the swells' relief, the gloss, and half the face's width. Temper bands are the
    /// seven, sRGB packed as `0xRRGGBB` at even steps from the middle to the toe; on a bead in a
    /// colour of the user's own (`own`, W68) they tint that colour, which the middle keeps.
    #[must_use]
    pub fn shader_numbers(&self, face_mm: f64, length_mm: Option<f64>, own: Option<[u8; 3]>) -> [f32; 12] {
        // each pass side by side has the look of a bead as wide as it
        let runs = if self.passes { runs_across(face_mm) } else { 1.0 };
        let k = texture_scale(face_mm / runs);
        let mut look = self.scaled(k);
        // how far a ripple bows back goes with the whole face: else it is a straight line on a
        // wide one
        if let Some(r) = look.ripple.as_mut().filter(|r| r.weave == Weave::Crescent) {
            r.curve *= face_mm / runs / REFERENCE_FACE_MM / k;
        }
        let mut kind = [0.0; 8];
        if let Some(p) = look.puddles {
            let length = length_mm.unwrap_or(face_mm);
            let form = match p.form {
                Puddle::Round => 10.0,
                Puddle::Tear => 11.0,
                Puddle::Leaning => 12.0,
            };
            kind = [form, p.pitch, p.amp, p.rough, length, p.crater, p.lines, tack_puddles(length, face_mm, p.step)];
        } else if let Some(r) = look.ripple {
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
        } else if let Some(g) = look.grain {
            kind[..4].copy_from_slice(&[8.0, g.cell, g.relief, g.pits]);
        } else if let Some(f) = look.flutes {
            kind[..3].copy_from_slice(&[9.0, f.pitch, f.amp]);
        } else if let Colour::Temper { bands, mixed } = look.colour {
            kind[0] = 7.0;
            let band = |at: f64| {
                let base = band_at(bands, at);
                mixed.map_or(base, |(other, share)| mix(base, band_at(other, at), share))
            };
            for (i, slot) in kind[1..].iter_mut().enumerate() {
                let at = i as f64 / 6.0;
                let [r, g, b] = own.map_or(band(at), |own| tinted(own, band(at), band(0.0), at)).map(u32::from);
                *slot = f64::from(r << 16 | g << 8 | b);
            }
        }
        if self.passes {
            kind[7] = runs;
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

/// `own` as the bands tint it at `at` (0 the middle, 1 the toe), where they are `band` and
/// `middle` in the middle: itself there, and beside it changed by as much as they change, with
/// some of `band` itself, which shows on a colour with no room to change.
fn tinted(own: [u8; 3], band: [u8; 3], middle: [u8; 3], at: f64) -> [u8; 3] {
    let moved: [u8; 3] = std::array::from_fn(|k| (i32::from(own[k]) + i32::from(band[k]) - i32::from(middle[k])).clamp(0, 255) as u8);
    mix(moved, band, 0.35 * at)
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

/// The colour a weld's bead is shown in: the user's own (W68), else the `standard` one (weld blue
/// where none is set) with its process's slag tint.
#[must_use]
pub fn bead_colour(weld: &WeldSettings, standard: Option<[u8; 3]>) -> [u8; 3] {
    let standard = standard.unwrap_or(BLUE);
    weld.bead_colour.unwrap_or_else(|| match look_of(weld).map(|l| l.colour) {
        Some(Colour::Slag(share)) => mix(standard, SLAG, share),
        _ => standard,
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
    /// 24, 241, 242, 741: rough flash grain (Q253 C).
    UpsetButt,
    /// 25: the upset's folds, running along the weld.
    ResistanceButt,
    /// 47: soft wrinkles across the bulge, uneven.
    GasPressure,
    /// 185: fine even marks the turning arc leaves, bowed forward.
    MagneticArcButt,
    /// 27, 742, 743: fine trim lines along (Q254 A).
    HfSeam,
    /// 71: coarse rough cast (Q255 C).
    Thermite,
    /// 22, 221-226: the wheel electrode's marks, arcs across the seam.
    ResistanceSeam,
    /// 78, 783-787: flutes pressed outward round the collar.
    Stud,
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
            "24" | "241" | "242" | "741" => Self::UpsetButt,
            "25" => Self::ResistanceButt,
            "47" => Self::GasPressure,
            "185" => Self::MagneticArcButt,
            "27" | "742" | "743" => Self::HfSeam,
            "71" => Self::Thermite,
            "22" | "221" | "222" | "223" | "224" | "225" | "226" => Self::ResistanceSeam,
            "78" | "783" | "784" | "785" | "786" | "787" => Self::Stud,
            _ => return None,
        })
    }

    /// The family's look at [`REFERENCE_FACE_MM`].
    #[must_use]
    pub fn look(self) -> Look {
        let rough = |cell, relief, pits| Some(Grain { cell, relief, pits });
        match self {
            Self::MigMag => Look { ripple: Some(Ripple::new(2.4, 0.22, 1.6)), ..PASS },
            Self::FluxCored => Look { ripple: Some(Ripple::new(1.6, 0.14, 1.4)), gloss: 0.2, colour: Colour::Slag(0.55), ..PASS },
            Self::Stick => Look { ripple: Some(Ripple { irregular: 0.35, ..Ripple::new(2.2, 0.22, 1.8) }), ..PASS },
            Self::Tig => Look { cup: Some(Cup { rock: 1.6, sway: 0.28, radius: 0.42, amp: 0.22, lines: 0.8 }), gloss: 0.6, ..PASS },
            Self::Plasma => Look { ripple: Some(Ripple { sharp: 4.0, lines: 0.8, ..Ripple::new(0.9, 0.09, 1.4) }), gloss: 0.6, ..PASS },
            Self::SubmergedArc => {
                Look { ripple: Some(Ripple { irregular: 0.5, sharp: 1.0, ..Ripple::new(6.0, 0.20, 1.0) }), swells: 0.27, gloss: 0.75, ..PASS }
            }
            Self::Electroslag => Look { ripple: Some(Ripple { sharp: 1.5, ..Ripple::new(3.0, 0.08, 0.8) }), ..PLAIN },
            Self::Gas => Look { ripple: Some(Ripple { irregular: 0.4, sharp: 1.5, ..Ripple::new(2.0, 0.12, 1.8) }), gloss: 0.3, ..PASS },
            Self::Laser => Look { gloss: 0.45, colour: Colour::Temper { bands: TEMPER_BLUE, mixed: Some((TEMPER_REAL, 0.5)) }, ..PLAIN },
            Self::ElectronBeam => Look { gloss: 0.45, colour: Colour::Temper { bands: TEMPER_BLUE_FAINT_STRAW_TOES, mixed: None }, ..PLAIN },
            Self::Friction => Look { ripple: Some(Ripple { weave: Weave::Arc, lines: 0.9, ..Ripple::new(1.0, 0.15, 1.0) }), gloss: 0.5, ..PLAIN },
            Self::Ultrasonic => Look { pyramid: Some(2.0), ..PLAIN },
            Self::Explosion => Look { hooked: true, gloss: 0.4, ..PLAIN },
            Self::Diffusion | Self::ColdPressure => Look { grain: rough(0.21, 0.09, 0.5), gloss: 0.2, ..PLAIN },
            Self::MagneticPulse => Look { ripple: Some(Ripple { sharp: 2.0, ..Ripple::new(0.4, 0.025, 0.0) }), gloss: 0.6, ..PLAIN },
            Self::UpsetButt => Look { grain: rough(0.45, 0.28, 0.8), gloss: 0.15, ..PLAIN },
            Self::ResistanceButt => Look { along: Some(1.7), noise: 0.06, gloss: 0.25, ..PLAIN },
            Self::GasPressure => Look {
                ripple: Some(Ripple { irregular: 0.8, sharp: 1.0, lines: 0.7, ..Ripple::new(3.2, 0.2, 0.6) }),
                swells: 0.15,
                gloss: 0.3,
                ..PLAIN
            },
            Self::MagneticArcButt => Look { ripple: Some(Ripple { sharp: 2.0, lines: 0.8, ..Ripple::new(1.2, 0.12, -1.6) }), gloss: 0.4, ..PLAIN },
            Self::HfSeam => Look { along: Some(0.5), gloss: 0.55, ..PLAIN },
            Self::Thermite => Look { grain: rough(1.2, 1.2, 1.7), gloss: 0.1, ..PLAIN },
            Self::ResistanceSeam => {
                Look { ripple: Some(Ripple { weave: Weave::Arc, sharp: 2.0, lines: 0.9, ..Ripple::new(3.3, 0.3, 0.9) }), ..PLAIN }
            }
            Self::Stud => Look { flutes: Some(Flutes { pitch: 4.5, amp: 0.54 }), ..PLAIN },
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
            Self::B => Look { ripple: Some(Ripple { sharp: 2.0, ..Ripple::new(1.2, 0.05, 1.0) }), gloss: 0.5, ..PASS },
            Self::D => Look { ripple: Some(Ripple { irregular: 0.2, ..Ripple::new(1.4, 0.13, 1.4) }), gloss: 0.4, ..PASS },
            Self::G => Look { ripple: Some(Ripple { irregular: 0.4, ..Ripple::new(2.2, 0.18, 1.6) }), noise: 0.015, gloss: 0.3, ..PASS },
            Self::S => Look { ripple: Some(Ripple { sharp: 1.5, ..Ripple::new(1.0, 0.04, 1.2) }), gloss: 0.6, ..PASS },
            Self::P => Look { ripple: Some(Ripple::new(0.7, 0.08, 1.4)), gloss: 0.5, ..PASS },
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

/// The look of a tack made by `process`: its own puddles ([`Puddles`]) for a process that lays
/// passes, in that process's colour; another process's look as it is.
#[must_use]
pub fn tack_look(process: &str) -> Option<Look> {
    let look = process_look(process)?;
    if !look.passes {
        return Some(look);
    }
    let number = process.split(['+', '-']).next().unwrap_or(process);
    // one design, each process by how its puddle freezes; with the grain over it, and the gloss
    let mag = Puddles { form: Puddle::Round, pitch: 2.0, amp: 0.42, rough: 0.15, crater: 0.36, lines: 0.9, step: 0.7 };
    let (puddles, noise, gloss) = match Family::of(number)? {
        // rough and matt, a big crater
        Family::Stick => (Puddles { pitch: 2.2, rough: 0.9, crater: 0.44, lines: 0.7, step: 0.8, ..mag }, 0.25, 0.25),
        // smooth and shiny, the ripples crowded to the front
        Family::MigMag if number == "131" => {
            (Puddles { form: Puddle::Leaning, pitch: 1.7, amp: 0.34, rough: 0.0, crater: 0.38, lines: 0.6, step: 0.8 }, 0.0, 0.75)
        }
        // teardrops, a small crater in the round end
        Family::Tig => (Puddles { form: Puddle::Tear, pitch: 1.5, amp: 0.22, rough: 0.04, crater: 0.2, lines: 0.6, step: 0.58 }, 0.0, 0.7),
        Family::Plasma => (Puddles { form: Puddle::Tear, pitch: 0.9, amp: 0.16, rough: 0.04, crater: 0.14, lines: 0.6, step: 0.58 }, 0.0, 0.7),
        Family::FluxCored => (Puddles { pitch: 1.7, amp: 0.36, rough: 0.35, crater: 0.4, lines: 0.75, ..mag }, 0.12, 0.15),
        Family::SubmergedArc => (Puddles { form: Puddle::Round, pitch: 4.0, amp: 0.3, rough: 0.3, crater: 0.3, lines: 0.35, step: 1.0 }, 0.0, 0.75),
        Family::Gas => (Puddles { pitch: 1.6, amp: 0.24, rough: 0.3, crater: 0.5, lines: 0.45, ..mag }, 0.0, 0.3),
        // MAG: even, boldly ringed
        _ => (mag, 0.0, 0.35),
    };
    Some(Look { puddles: Some(puddles), noise, gloss, colour: look.colour, ..PLAIN })
}

/// The look of a weld of `weld_type` (as a weld record names it) made by `process`.
#[must_use]
pub fn look_for(weld_type: &str, process: &str) -> Option<Look> {
    if weld_type == "tack" { tack_look(process) } else { process_look(process) }
}

/// The texture `weld` shows at [`REFERENCE_FACE_MM`]: none when it is switched off for this
/// weld or the process has no look.
#[must_use]
pub fn look_of(weld: &WeldSettings) -> Option<Look> {
    if weld.plain_texture {
        return None;
    }
    look_for(&weld.weld_type, weld.process.as_deref()?)
}

#[cfg(test)]
#[path = "weld_process_tests.rs"]
mod tests;
