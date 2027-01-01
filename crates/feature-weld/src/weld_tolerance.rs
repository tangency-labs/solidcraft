//! Weld tolerances (Q135, Q190): per kind of joint and kind of deviation, how far a model may be
//! off before a weld says so, past which value the notice adds "outside <standard>", and past which
//! no sensible weld is left. Geometry is always built on the real faces; these values decide only
//! the notice, the size compensation and the refusal.
//!
//! Each value comes from a standard, named in [`Band::source`], or is proposed where none gives one
//! ([`Band::proposed`]). ISO 2553 documents take ISO 5817:2023 (Table 1 rows 1.10, 1.20, 3.1, 3.2),
//! or ISO 10042:2018 (rows 1.12, 1.13, 3.1, 3.2) for a weld naming it, ISO 13919-1:2019 (rows 3.1,
//! 3.2) for a beam weld, ISO 9692-1 and ISO 13920:2023; AWS A2.4 documents take AWS D1.1:2025
//! (7.21, 7.23, Table 7.9, Table 8.1, 10.23; the 2000 edition's numbers in brackets) and, for a
//! fillet's gap on thin sheet, AWS D1.3:2018. Of D1.1's two values, inch and [mm], a design in
//! inches or feet takes the first ([`Family::AwsInch`]), any other the second.
//! Where only one family gives a value, both use it. The user can replace a silent band
//! ([`Band::with_override`]).

/// Lengths are millimetres, tilts degrees.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    /// ISO 2553 documents: ISO 5817's rows.
    Iso,
    /// ISO 2553 documents whose weld names ISO 10042 (arc-welded aluminium): its own rows where
    /// they differ from ISO 5817 (convexity, throat, misalignment, fillet gap), the ISO rows
    /// elsewhere.
    IsoAluminium,
    /// AWS documents, AWS D1.1's values in mm.
    Aws,
    /// AWS documents of a design in inches or feet: AWS D1.1's values in inches (its 1/16 in for its 2 mm).
    AwsInch,
}

/// Whether a design whose length unit is `mm_per_unit` mm is in inches or feet, and takes a standard's own values in
/// inches where it gives both ([`crate::weld::WeldSettings::inches`]).
pub fn in_inches(mm_per_unit: f64) -> bool {
    crate::symbol_drawing::size_step(mm_per_unit) < 0.1
}

impl Family {
    /// The family of a document's symbol standard (`WeldSettings::symbol_standard`):
    /// [`crate::symbol_standard::Standard::limits`]. ISO's for one this build does not know, which the user
    /// is told ([`crate::weld_standard_unknown`]).
    pub fn of(symbol_standard: &str) -> Self {
        crate::symbol_drawing::Convention::named(symbol_standard).map_or(Self::Iso, |convention| convention.standard().limits)
    }

    /// The family a weld's limits come from: its document's ([`Family::of`]), ISO 10042's in an
    /// ISO document when the weld's quality names it (`ISO 10042-C`). An AWS document keeps AWS
    /// D1.1's values whatever the quality names, as for ISO 5817.
    pub fn of_weld(symbol_standard: &str, quality: Option<&str>) -> Self {
        match Self::of(symbol_standard) {
            Self::Iso if quality.is_some_and(|q| q.starts_with("ISO 10042-")) => Self::IsoAluminium,
            family => family,
        }
    }

    /// AWS D1.1's own value for this family: `sixteenths` of an inch, or `mm`.
    pub(crate) fn aws_size(self, sixteenths: f64, mm: f64) -> f64 {
        if self == Self::AwsInch { sixteenths * 25.4 / 16.0 } else { mm }
    }
}

/// ISO 5817 / ISO 10042 / ISO 13919-1 quality level; C when the weld names none, as BS EN
/// 1090-2:2008+A1:2011 does: no execution class given is EXC2 (4.1.2), whose level is C (7.6).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Level {
    B,
    #[default]
    C,
    D,
}

/// The kinds of joint the values differ by. A tack takes its joint's own kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Joint {
    Fillet,
    Butt,
    Edge,
    Plug,
    /// Resistance spot, seam and projection welds.
    Resistance,
    /// Laser or electron-beam spot or seam on lapped sheets.
    Fusion,
    /// Laser through a skin into a web.
    Stake,
    Stud,
    Surfacing,
}

/// What is off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Deviation {
    /// The parts apart where they should touch.
    Gap,
    /// One part reaching into the other.
    Overlap,
    /// Faces that should be square or parallel, in degrees.
    Tilt,
    /// The joint's section changing along the weld.
    Drift,
    /// A leg, cap, footprint or collar past its face's edge; a resistance spot nearer an edge than its
    /// standard asks.
    Toe,
    /// Sideways offset: a butt's high-low, a stake line off the web's middle.
    Misalignment,
    /// A fillet's convex face: its height over the line between its toes.
    Convexity,
    /// A fillet's concave face: the throat it takes below the weld's size.
    Concavity,
}

impl Deviation {
    pub const ALL: [Self; 8] = [Self::Gap, Self::Overlap, Self::Tilt, Self::Drift, Self::Toe, Self::Misalignment, Self::Convexity, Self::Concavity];

    /// The key a user's value is saved under (`WeldSettings::tolerances`).
    pub fn key(self) -> &'static str {
        match self {
            Self::Gap => "gap",
            Self::Overlap => "overlap",
            Self::Tilt => "tilt",
            Self::Drift => "drift",
            Self::Toe => "toe",
            Self::Misalignment => "misalignment",
            Self::Convexity => "convexity",
            Self::Concavity => "concavity",
        }
    }

    /// The deviations a weld of type `weld_type`, a butt weld in `groove`, is judged by with the user's own value
    /// where one is given: the ones the Weld panel asks. A builder that begins to read another adds it here (W645).
    pub fn judged(weld_type: &str, groove: &str) -> &'static [Self] {
        match (weld_type, groove) {
            ("fillet", _) => &[Self::Gap, Self::Overlap, Self::Convexity, Self::Concavity],
            ("butt", "flare_v") => &[Self::Gap],
            ("butt", "flare_bevel") => &[],
            ("butt", _) => &[Self::Tilt, Self::Misalignment],
            ("edge", _) => &[Self::Gap, Self::Overlap, Self::Tilt, Self::Drift, Self::Misalignment],
            ("stud", _) => &[Self::Gap, Self::Overlap, Self::Tilt, Self::Toe],
            _ => &[],
        }
    }
}

/// The sizes a value is read from, in mm.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sizes {
    /// The thinner part's thickness (fusion: the top sheet; stake: the skin).
    pub t: f64,
    /// A fillet's throat a; from its leg when not given.
    pub a: Option<f64>,
    /// The weld's own size across a gap, past which it is refused (Q227): an edge cap's height, a
    /// fusion zone's depth, a stud collar's height. A fillet's leg gives its
    /// throat when `a` is not given; a fillet's gap is refused past its standard instead (29 Nov).
    pub reach: Option<f64>,
    /// The shorter leg of an angle (ISO 13920 Table 2); 400 mm or less when not given.
    pub l: Option<f64>,
    /// A circumferential joint of tubes (ISO 5817 5072, AWS girth welds).
    pub tube: bool,
    /// The weld's quality names ISO 13919-1 (beam welds): its own misalignment row in an ISO document.
    pub beam: bool,
    /// A fillet on the ends of two sheets, corner to corner, both of 11 gauge or thinner (AWS D1.3 Figure 5.2A).
    pub corner: bool,
    /// A fillet's face width between its toes (ISO 5817's b, AWS D1.1's W).
    pub b: Option<f64>,
}

/// How far a deviation may go.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Band {
    /// Up to this the weld counts as perfect: no notice. Callers raise it to the zone tolerance.
    pub silent: f64,
    /// Past this the notice adds "outside" the standard named in `source`.
    pub outside: Option<f64>,
    /// Past this no sensible weld is left: refused, naming the fix.
    pub refused_past: Option<f64>,
    /// Where the band's values come from; kept when the user sets `silent`, so the "outside"
    /// notice still names it.
    pub source: &'static str,
    pub proposed: bool,
    /// `silent` is the user's own value, not `source`'s.
    pub user: bool,
}

impl Band {
    /// The band with the user's own silent value, when given.
    pub fn with_override(self, silent: Option<f64>) -> Self {
        match silent {
            Some(silent) => Self { silent, user: true, ..self },
            None => self,
        }
    }
}

/// The accuracy of a built bead (Q190), proposed where no standard gives a value.
pub const ACCURACY: f64 = 0.1;
/// A fillet joint's angles in ISO 9692-1 Table 3: a T welded from one side, a corner joint.
pub const FILLET_T_DEGREES: [f64; 2] = [70.0, 100.0];
pub const FILLET_CORNER_DEGREES: [f64; 2] = [60.0, 120.0];

const ISO_5817_GAP: &str = "ISO 5817:2023 Table 1 row 3.2 (617)";
const ISO_10042_GAP: &str = "ISO 10042:2018 Table 1 row 3.2 (617)";
const AWS_GAP: &str = "AWS D1.1:2025 7.21.1 (2000: 5.22.1)";
// (each in mm, and with the inch value that a design in inches takes)
const AWS_HEAVY_GAP: [&str; 2] = [
    "AWS D1.1:2025 7.21.1 (parts 75 mm or thicker: over 5 mm only on suitable backing, at most 8 mm)",
    "AWS D1.1:2025 7.21.1 (parts 3 in or thicker: over 3/16 in only on suitable backing, at most 5/16 in)",
];
const AWS_SHEET_GAP: [&str; 2] = [
    "AWS D1.3:2018 Figures 5.2B and 5.2C (t/2; at most 5 mm by AWS D1.1:2025 7.21.1)",
    "AWS D1.3:2018 Figures 5.2B and 5.2C (t/2; at most 3/16 in by AWS D1.1:2025 7.21.1)",
];
const AWS_SHEET_CORNER_GAP: [&str; 2] = [
    "AWS D1.3:2018 Figure 5.2A (t/4; at most 5 mm by AWS D1.1:2025 7.21.1)",
    "AWS D1.3:2018 Figure 5.2A (t/4; at most 3/16 in by AWS D1.1:2025 7.21.1)",
];
/// The thickest sheet (mm) of [`AWS_SHEET_CORNER_GAP`]: 11 gauge (D1.3 Table D.1).
pub(crate) const AWS_SHEET_CORNER_MAX: f64 = 3.04;
/// AWS D1.1:2025 Figure 7.3 (A)'s ±1/16 in [2 mm] on a groove's root opening, no backing, root not
/// backgouged: the tightest of its cases ((B) on backing +6 -2, (C) backgouged +2 -3). shortcut: the 2 mm in a design in
/// inches too: the groove builder reads it without the weld's settings; give it to `FillOptions` if asked for.
pub const AWS_ROOT_OPENING: f64 = 2.0;
const ISO_5817_CONVEXITY: &str = "ISO 5817:2023 Table 1 row 1.10 (503)";
const ISO_10042_CONVEXITY: &str = "ISO 10042:2018 Table 1 row 1.12 (503)";
const AWS_CONVEXITY: &str = "AWS D1.1:2025 7.23.1, Table 7.9 Schedule C (2000: 5.24.3)";
// the standards only: the notice's own words say why (a throat short along the whole weld is a
// long imperfection), so they can be translated
const CONCAVITY: &str = "ISO 5817:2023 Table 1 row 1.20 (5213) and AWS D1.1:2025 Table 8.1 (6)";
const CONCAVITY_10042: &str = "ISO 10042:2018 Table 1 row 1.13 (5213)";
const ISO_13920: &str = "ISO 13920:2023 4.2 Table 2, class B";
const ISO_13919: &str = "ISO 13919-1:2019 Table 1 row 3.2 (508)";
const ISO_13919_HIGH_LOW: &str = "ISO 13919-1:2019 Table 1 row 3.1 (507)";

/// The widest root opening a groove weld bridges between plates `t` thick (the thinner): the most
/// AWS D1.1:2025 7.21.4.2 lets be corrected by welding, twice the thinner plate and at most 20 mm.
/// Past it a groove weld is refused, naming the gap (W30).
pub fn butt_gap_past(t: f64) -> f64 {
    (2.0 * t).min(20.0)
}

fn band(silent: f64, outside: Option<f64>, source: &'static str, proposed: bool) -> Band {
    Band { silent, outside, refused_past: None, source, proposed, user: false }
}

fn accuracy() -> Band {
    band(ACCURACY, None, "proposed: the accuracy of a built bead", true)
}

/// ISO 13920:2023 4.2 Table 2, class B, by the shorter leg: ±45′ to 400 mm, ±30′ to 1000, ±20′ above.
fn angle(l: Option<f64>) -> Band {
    let minutes = match l.unwrap_or(0.0) {
        l if l <= 400.0 => 45.0,
        l if l <= 1000.0 => 30.0,
        _ => 20.0,
    };
    band(minutes / 60.0, None, ISO_13920, true)
}

/// ISO 13919-1 Table 1 row 3.2: angular misalignment of beam welds.
fn beam_angle(level: Level) -> Band {
    band(
        match level {
            Level::B => 1.0,
            Level::C => 2.0,
            Level::D => 4.0,
        },
        Some(4.0),
        ISO_13919,
        false,
    )
}

/// ISO 5817 row 3.2 (incorrect root gap of a fillet, 617) at `level`; ISO 10042 row 3.2 for
/// `aluminium`, which does not split by thickness.
fn fillet_gap_iso(aluminium: bool, level: Level, t: f64, a: f64) -> f64 {
    if aluminium {
        return match level {
            Level::B => (0.5 + 0.1 * a).min(3.0),
            Level::C => (0.5 + 0.15 * a).min(4.0),
            Level::D => (1.0 + 0.2 * a).min(5.0),
        };
    }
    match (level, t <= 3.0) {
        (Level::B, true) => 0.2 + 0.1 * a,
        (Level::C, true) => 0.3 + 0.1 * a,
        (Level::D, true) => 0.5 + 0.1 * a,
        (Level::B, false) => (0.5 + 0.1 * a).min(2.0),
        (Level::C, false) => (0.5 + 0.2 * a).min(3.0),
        (Level::D, false) => (1.0 + 0.3 * a).min(4.0),
    }
}

/// The throat a fillet of these legs is judged by in a row written for a: the nominal throat thickness is the height
/// of the largest isosceles triangle in the section (ISO 2553:2019 3.16), the shorter leg's.
pub fn throat_of_legs([z1, z2]: [f64; 2]) -> f64 {
    z1.min(z2) / std::f64::consts::SQRT_2
}

/// ISO 5817 row 1.10 (excessive convexity of a fillet, 503) at `level`, for a face `b` wide;
/// ISO 10042 row 1.12 for `aluminium`: 1.5 mm in place of 1 mm, level D 0.3 b.
fn convexity_iso(aluminium: bool, level: Level, b: f64) -> f64 {
    let (k, max) = match level {
        Level::B => (0.1, 3.0),
        Level::C => (0.15, 4.0),
        Level::D if aluminium => (0.3, 5.0),
        Level::D => (0.25, 5.0),
    };
    let base = if aluminium { 1.5 } else { 1.0 };
    (base + k * b).min(max)
}

/// AWS D1.1:2025 Table 7.9 Schedule C's convexity C by face width W (7.23.1): 1/16 in [2 mm] up to
/// 5/16 in [8 mm], 1/8 in [3 mm] below 1 in [25 mm], 3/16 in [5 mm] from 1 in, in the unit of `family`.
fn convexity_aws(family: Family, w: f64) -> f64 {
    if w <= family.aws_size(5.0, 8.0) + READ {
        family.aws_size(1.0, 2.0)
    } else if w < family.aws_size(16.0, 25.0) - READ {
        family.aws_size(2.0, 3.0)
    } else {
        family.aws_size(3.0, 5.0)
    }
}

/// Rounding (mm) of a size read off the model, whose inches are no whole numbers of mm.
pub(crate) const READ: f64 = 1e-6;

/// The root opening an AWS document's fillet takes with no larger leg, between parts the thinner of
/// which is `t` thick (0 where not known), and its source: AWS D1.1 7.21.1's 1/16 in [2 mm], but on sheet steel at most AWS
/// D1.3's share of the sheet's thickness: half of it in a lap or a T joint (18 to 7 gauge, 1.2 to 4.6 mm;
/// from 4 mm on D1.1's is the smaller), a quarter in a `corner` joint (18 to 11 gauge). Thinner sheet
/// by the same share.
fn fillet_gap_aws(family: Family, t: f64, corner: bool) -> (f64, &'static str) {
    let own = family.aws_size(1.0, 2.0);
    let (share, most, [metric, inch]) = if corner { (0.25, AWS_SHEET_CORNER_MAX, AWS_SHEET_CORNER_GAP) } else { (0.5, f64::INFINITY, AWS_SHEET_GAP) };
    let source = if family == Family::AwsInch { inch } else { metric };
    let sheet = t > 0.0 && t <= most && share * t < own;
    if sheet { (share * t, source) } else { (own, AWS_GAP) }
}

/// ISO 5817 row 3.1 (linear misalignment) at `level`: plates (5071) or tubes (5072); ISO 10042
/// row 3.1 (507) for `aluminium`, plates and longitudinal welds or circumferential welds, not split
/// by thickness.
fn high_low_iso(aluminium: bool, level: Level, t: f64, tube: bool) -> f64 {
    if aluminium {
        let (k, max, tube_max) = match level {
            Level::B => (0.2, 2.0, 4.0),
            Level::C => (0.3, 4.0, 6.0),
            Level::D => (0.4, 8.0, 10.0),
        };
        return (k * t).min(if tube { tube_max } else { max });
    }
    let (k, max, tube_max) = match level {
        Level::B => (0.1, 3.0, 2.0),
        Level::C => (0.15, 4.0, 3.0),
        Level::D => (0.25, 5.0, 4.0),
    };
    if tube {
        (0.5 * t).min(tube_max)
    } else if t <= 3.0 {
        0.2 + k * t
    } else {
        (k * t).min(max)
    }
}

/// ISO 13919-1:2019 Table 1 row 3.1 (linear misalignment of beam welds, 507) at `level`: plates and
/// longitudinal welds (Figure 1), or circumferential welds (Figure 2, `tube`).
fn high_low_beam(level: Level, t: f64, tube: bool) -> f64 {
    let (k, round, max) = match level {
        Level::B => (0.1, 0.2, 2.0),
        Level::C => (0.15, 0.3, 2.0),
        Level::D => (0.25, 0.5, 3.0),
    };
    if tube {
        (round * t).min(max)
    } else if t <= 3.0 {
        0.2 + k * t
    } else {
        (k * t).min(max)
    }
}

/// How deep a weld's face may lie below the sheets it joins, `t` thick (the thinner), at `level`, and
/// the standard's row: ISO 5817:2023 Table 1 no. 1.14 (509, 511), ISO 10042:2018 Table 1 no. 1.16 for
/// aluminium. Both permit it as short imperfections only, never all along a weld. `None`: at no
/// depth (level B on sheets to 3 mm). An AWS document takes ISO 5817's, as a groove's concave face does.
pub fn sagging(family: Family, level: Level, t: f64) -> (Option<f64>, &'static str) {
    let aluminium = family == Family::IsoAluminium;
    let (share, most) = match level {
        Level::B => (0.05, 0.5),
        Level::C => (0.1, 1.0),
        Level::D if aluminium => (0.2, 1.5),
        Level::D => (0.25, 2.0),
    };
    let none = level == Level::B && !aluminium && t <= 3.0;
    let source = if aluminium { "ISO 10042:2018 Table 1 row 1.16" } else { "ISO 5817:2023 Table 1 row 1.14" };
    ((!none).then(|| (share * t).min(most)), source)
}

/// The band for `deviation` at a `joint` of these `sizes`, or `None` where it does not apply (a
/// fillet's tilt: the bead follows the faces at any angle, [`FILLET_T_DEGREES`] names the joint's
/// range).
pub fn tolerance(family: Family, joint: Joint, deviation: Deviation, sizes: Sizes, level: Level) -> Option<Band> {
    use Deviation as D;
    use Joint as J;
    let Sizes { t, reach, l, tube, beam, corner, .. } = sizes;
    let aluminium = family == Family::IsoAluminium;
    let iso = |iso_5817: &'static str, iso_10042: &'static str| if aluminium { iso_10042 } else { iso_5817 };
    Some(match (joint, deviation) {
        // a root gap (AlexanderMech, 29 Nov): silent within the document's own limit, built with both
        // legs grown by the whole gap and a notice past it, refused past the standard's last limit
        // (ISO 5817 / ISO 10042 level D; AWS's 5 mm), naming how far to close the gap
        (J::Fillet, D::Gap) => match family {
            Family::Iso | Family::IsoAluminium => {
                let a = sizes.a.or(reach.map(|z| z / std::f64::consts::SQRT_2))?;
                let past = fillet_gap_iso(aluminium, Level::D, t, a);
                let source = iso(ISO_5817_GAP, ISO_10042_GAP);
                Band { refused_past: Some(past), ..band(fillet_gap_iso(aluminium, level, t, a), None, source, false) }
            }
            Family::Aws | Family::AwsInch => {
                let (silent, source) = fillet_gap_aws(family, t, corner);
                // (7.21.1's 3/16 in [5 mm], the most root opening a fillet may have; 5/16 in [8 mm] where the thinner part has
                // 3 in [75 mm], on backing, which a fillet does not model: the source says so. `t` is infinite where not known)
                let heavy = t.is_finite() && t >= family.aws_size(48.0, 75.0) - READ;
                let [metric, inch] = AWS_HEAVY_GAP;
                let (most, source) = match family {
                    _ if !heavy => (family.aws_size(3.0, 5.0), source),
                    Family::AwsInch => (family.aws_size(5.0, 8.0), inch),
                    _ => (family.aws_size(5.0, 8.0), metric),
                };
                Band { refused_past: Some(most), ..band(silent, None, source, false) }
            }
        },
        (J::Fillet, D::Tilt | D::Drift | D::Misalignment) => return None,
        // a convex face (ISO 5817 / ISO 10042 503, AWS D1.1 Table 7.9 Schedule C): silent within
        // the document's level, "outside" past level D (ISO) or the one limit (AWS); never refused,
        // the weld builds
        (J::Fillet, D::Convexity) => {
            let b = sizes.b?;
            match family {
                Family::Iso | Family::IsoAluminium => band(
                    convexity_iso(aluminium, level, b),
                    Some(convexity_iso(aluminium, Level::D, b)),
                    iso(ISO_5817_CONVEXITY, ISO_10042_CONVEXITY),
                    false,
                ),
                Family::Aws | Family::AwsInch => band(convexity_aws(family, b), Some(convexity_aws(family, b)), AWS_CONVEXITY, false),
            }
        }
        // a concave face that takes the throat below the weld's size: ISO 5817, ISO 10042 and AWS
        // D1.1 allow a short throat only over part of the weld (ISO: short imperfections, 25 % of
        // it; AWS: 10 %), so a modelled face, the whole weld long, is outside at any depth past the
        // accuracy of a built bead; a concave face whose legs keep the size takes nothing
        (J::Fillet, D::Concavity) => band(ACCURACY, Some(ACCURACY), iso(CONCAVITY, CONCAVITY_10042), false),
        (_, D::Convexity | D::Concavity) => return None,
        // shortcut: "outside" on the throat a shortened leg loses (ISO 5817 5213, AWS Table 8.1) comes with the leg shortening
        (J::Fillet | J::Butt | J::Edge, D::Toe) => accuracy(),
        (J::Butt, D::Gap) => {
            // the opening is part of the groove and filled as modelled: no notice up to the most
            // that AWS lets be corrected by welding before joining, outside and refused past it
            // (shortcut: 3/4 in [20 mm] in the table; the groove builder's own checks keep the 20 mm)
            let past = butt_gap_past(t).min(family.aws_size(12.0, 20.0));
            Band {
                refused_past: Some(past),
                ..band(
                    past,
                    Some(past),
                    "proposed: filled as modelled; outside past AWS D1.1:2025 7.21.4.2's correction limit (2000: 5.22.4.3), also for \
                     ISO documents",
                    true,
                )
            }
        }
        (J::Butt | J::Edge | J::Plug, D::Tilt) => angle(l),
        (J::Butt, D::Drift) => {
            band(AWS_ROOT_OPENING, None, "AWS D1.1:2025 Figure 7.3 (2000: Figure 5.3), root opening as fit-up, also for ISO documents", false)
        }
        (J::Butt | J::Edge, D::Misalignment) => {
            // an edge stack's proud end takes a butt's high-low by analogy
            let edge = joint == J::Edge;
            match family {
                Family::Iso if beam => band(high_low_beam(level, t, tube), Some(high_low_beam(Level::D, t, tube)), ISO_13919_HIGH_LOW, edge),
                Family::Iso | Family::IsoAluminium => band(
                    high_low_iso(aluminium, level, t, tube),
                    Some(high_low_iso(aluminium, Level::D, t, tube)),
                    iso("ISO 5817:2023 Table 1 row 3.1", "ISO 10042:2018 Table 1 row 3.1 (507)"),
                    edge,
                ),
                Family::Aws | Family::AwsInch if tube => {
                    let v = (0.2 * t).min(family.aws_size(4.0, 6.0));
                    band(v, Some(v), "AWS D1.1:2025 10.23.1 (2000: 5.22.3.1)", edge)
                }
                Family::Aws | Family::AwsInch => {
                    let v = (0.1 * t).min(family.aws_size(2.0, 3.0));
                    band(v, Some(v), "AWS D1.1:2025 7.21.3 (2000: 5.22.3)", edge)
                }
            }
        }
        (J::Edge, D::Gap) => Band { refused_past: reach, ..band(0.1 * t, None, "proposed: TWI's 10 % of t for thin-sheet fusion joints", true) },
        (J::Plug, D::Gap) => {
            let source = if family == Family::AwsInch {
                "Q122: a notice at any gap; AWS D1.1:2025 7.21.1.1 (2000: 5.22.1.1): 1/16 in"
            } else {
                "Q122: a notice at any gap; AWS D1.1:2025 7.21.1.1 (2000: 5.22.1.1): 2 mm"
            };
            band(0.0, Some(family.aws_size(1.0, 2.0)), source, false)
        }
        (J::Plug, D::Drift | D::Toe | D::Misalignment) => return None,
        (J::Resistance, D::Gap) => band(ACCURACY, None, "proposed: no standard gives a number (ISO 14373 asks for contact)", true),
        (J::Resistance | J::Stud, D::Tilt) => angle(l),
        // (that standard is for steel: none for a weld naming ISO 10042, aluminium)
        (J::Resistance, D::Toe) if aluminium => return None,
        (J::Resistance, D::Toe) => band(ACCURACY, None, "ISO/DIS 14373:2013 clause 7 (1.25 d)", false),
        (J::Fusion | J::Stake, D::Gap) => {
            Band { refused_past: reach, ..band(0.1 * t, None, "proposed: TWI's 10 % of the top sheet for laser lap welds", true) }
        }
        (J::Fusion | J::Stake, D::Tilt) => beam_angle(level),
        (J::Stake, D::Toe) => return None,
        (J::Stud, D::Gap) => Band { refused_past: reach, ..accuracy() },
        (J::Resistance | J::Fusion, D::Drift | D::Misalignment) | (J::Stud, D::Drift | D::Misalignment) => return None,
        (J::Surfacing, D::Gap | D::Overlap | D::Tilt | D::Misalignment) => return None,
        // overlaps, the stake's drift and offset, the edge's drift, toes of spots, fusion zones,
        // studs and surfacing, the surfacing's drift: the accuracy of a built bead
        _ => accuracy(),
    })
}

#[cfg(test)]
#[path = "weld_tolerance_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
