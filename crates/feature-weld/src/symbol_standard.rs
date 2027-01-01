//! The standards a weld symbol is drawn in, a [`Standard`] each: all that differs between their
//! drawings. The drawing ([`crate::symbol_drawing`]), the sizes a symbol gives, the tolerances and the
//! app's lists read it there; none of them asks which standard it is.
//!
//! A further standard is a [`Convention`] and its row in [`STANDARDS`], with a [`Layout`] of its own
//! where it does not put the weld on the line as signs: the compiler then names each `match` that has
//! no answer for it. What none of these can say (a sign of its own, a second line width) is a new
//! field here, filled in for every standard.

mod gb;
mod gost;
mod jis;

use crate::symbol_drawing::{
    Contour, Convention, IDENTIFICATION_GAP, IdentificationLine, Invalid, Kind, Result, ZED_BAR, ZED_HIGH, ZED_LEAN, elementary, pennant,
};
use crate::weld_tolerance::Family;
use solidcraft_geom::paper::Item;

/// How a standard writes and draws a weld.
pub struct Standard {
    /// Its saved name (`WeldSettings::symbol_standard`).
    pub name: &'static str,
    /// What a weld naming it is drawn in.
    pub convention: Convention,
    /// The limits its welds are held to: a choice of ours where it names none.
    pub limits: Family,
    pub layout: Layout,
    /// How far from the reference line the dashed one runs, in lettering heights; none: it has none.
    /// Which side it runs on is the convention's ([`Convention::identification`]).
    pub dashed: Option<f64>,
    /// With no dashed line drawn, the arrow side's sign stands above the line, not below it.
    pub arrow_side_above: bool,
    /// The size `g` the signs are drawn by, in lettering heights.
    pub sign_scale: f64,
    /// The radius of the all-around circle, in `g`.
    pub circle: f64,
    /// The sign a kind of weld is drawn with: its own, another's, or an error where there is none.
    pub sign: fn(Kind) -> Result<Kind>,
    /// The width and the height of a sign, for `g`.
    pub sign_size: fn(Kind, f64) -> Result<(f64, f64)>,
    /// An edge weld's three lines are closed by a line across their tops.
    pub edge_closed: bool,
    /// It has a sign for toes blended smoothly; else they take the convex face's.
    pub toes_sign: bool,
    pub sizes: Sizes,
    /// A fillet is given by its leg: a throat is written as the leg it has.
    pub by_leg: bool,
    pub lengths: Lengths,
    pub staggered: Staggered,
    /// What ends each item of a tail that has another below it.
    pub tail_between: &'static str,
    /// What it asks beyond these.
    pub rules: Rules,
}

/// The finishing methods a weld is saved with (`WeldSettings::finishing`).
pub const FINISHINGS: &[&str] = &["chipping", "grinding", "machining", "polishing"];

/// What a standard asks that most do not: [`Rules::NONE`], and what is other than that.
pub struct Rules {
    /// A fillet's two legs are written the smaller first, whichever member it lies on.
    pub smaller_leg_first: bool,
    /// A fillet with two different legs has no form.
    pub equal_legs_only: bool,
    /// It has no form for the depth a plug is filled to: the sign is drawn without it.
    pub no_filling: bool,
    /// Lengths in a row have no form without their count.
    pub needs_count: bool,
    /// The contour sign stands past a groove's included angle, not within it.
    pub contour_past_angle: bool,
    /// Its letters for the methods of finishing a weld's face, each after the method's saved name (one of
    /// [`FINISHINGS`]), to stand past the contour sign; empty: it has none. A method with no letter is not written: a
    /// sign shows that there is one ([`Standard::shows_finishing`]).
    pub finishing: &'static [(&'static str, &'static str)],
    /// The signs that have no rule for a size: they are drawn without the one the weld has.
    pub no_size: &'static [Kind],
    /// How the order of a groove weld and the run on its back is told.
    pub back_run: BackRun,
    /// A tack weld's lengths in the tail: their count, one's length and their pitch, centre to centre; none:
    /// as ISO 2553:2019 5.3.2.1 writes lengths, n × l (e).
    pub tacks: Option<fn(Option<&str>, &str, Option<&str>) -> String>,
    /// What it has no sign for of a weld, or asks beside its symbol, in words for the user
    /// (`WeldSettings::standard_told`); none: nothing is told.
    pub told: Option<fn(&crate::weld::WeldSettings, &crate::symbol_drawing::Weld, f64) -> Vec<String>>,
    /// How its lines and signs are drawn.
    pub drawn: Drawn,
}

/// How a standard's lines and signs are drawn, where that is not ISO 2553's way ([`Drawn::ISO`]). Lengths are
/// parts of `g` ([`Standard::sign_scale`]).
pub struct Drawn {
    /// The width of the reference lines and of the arrow line, as a part of the signs'.
    pub line_width: f64,
    /// The dash and the gap of the dashed line, in widths of the signs' lines.
    pub dashes: [f64; 2],
    /// The reference lines run on into the all-around circle, to its middle.
    pub lines_to_centre: bool,
    /// Draws a kind's sign: at x along the line and y off it, w wide and h high (below 0: under the line), its
    /// lines d wide. An edge weld's is not asked for where it is open on top ([`Standard::edge_closed`]).
    pub signs: fn(&mut Vec<Item>, Kind, f64, f64, f64, f64, f64),
    /// Its own contour signs; none: ISO's.
    pub contours: Option<Contours>,
    /// Draws the field weld's flag: from how far over the elbow its pole starts, how much higher than usual it
    /// stands, `g` and the line width.
    pub flag: fn(&mut Vec<Item>, f64, f64, f64, f64),
    /// The "Z" of staggered lengths: how far it reaches either side of the line, how far its slope leans either
    /// side of its middle, how long its arms are.
    pub zed: [f64; 3],
    /// A groove's root gap stands outside its sign, after the angle and with its letter b, both as high as the
    /// other lettering; else inside it.
    pub gap_outside: bool,
    /// Of two signs, neither with an upright side, the narrower stands under or over the wider one's middle; else
    /// they begin at one place.
    pub middles_in_line: bool,
    /// A backing strip's sign holds a letter ([`Strip`]), and there is none without it.
    pub lettered_backing: bool,
    /// Its sign for a weld on three sides of a part, a bracket open to the right: how far past the elbow it
    /// stands, how wide and how high it is; none: it has none.
    pub three_sides: Option<[f64; 3]>,
}

/// Contour signs of a standard's own.
pub struct Contours {
    /// Draws one past the sign of a kind that stands at x and y, is w wide and h high (below 0: under the line);
    /// then `g` and the line width.
    pub draw: fn(&mut Vec<Item>, Contour, Kind, [f64; 4], f64, f64),
    /// How far it reaches past that sign.
    pub room: fn(Contour) -> f64,
}

impl Drawn {
    /// As the signs were drawn before a standard gave proportions for them.
    pub const ISO: Self = Self {
        line_width: 1.0,
        dashes: [12.0, 3.0],
        lines_to_centre: false,
        signs: elementary,
        contours: None,
        flag: pennant,
        zed: [ZED_HIGH, ZED_LEAN, ZED_BAR],
        gap_outside: false,
        middles_in_line: false,
        lettered_backing: false,
        three_sides: None,
    };
}

/// A backing strip by what becomes of it, as `WeldSettings::root` says (ISO 2553:2019 and GB/T 324-2008, both
/// Table 3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Strip {
    Stays,
    Removed,
}

impl Strip {
    /// The strip of a weld whose root is `root` (one of `ROOTS`); none: it has none.
    pub fn of(root: &str) -> Option<Self> {
        match root {
            "backing_permanent" => Some(Self::Stays),
            "backing_removable" => Some(Self::Removed),
            _ => None,
        }
    }

    pub(crate) fn letters(self) -> &'static str {
        match self {
            Self::Stays => "M",
            Self::Removed => "MR",
        }
    }
}

/// How a standard tells whether the run on a groove weld's back is laid after the groove or before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackRun {
    /// By a reference line for each, the first operation's nearest the arrowhead.
    Lines,
    /// On one reference line, by these words in the tail; none: it is left unsaid.
    Tail { after: &'static str, before: Option<&'static str> },
}

impl Rules {
    /// As ISO 2553:2019 has it: one sign for a back run and a backing weld, a note telling a back run (Table 3
    /// No. 5, note d).
    pub const NONE: Self = Self {
        smaller_leg_first: false,
        equal_legs_only: false,
        no_filling: false,
        needs_count: false,
        contour_past_angle: false,
        finishing: &[],
        no_size: &[],
        back_run: BackRun::Tail { after: "back run", before: None },
        tacks: None,
        told: None,
        drawn: Drawn::ISO,
    };
}

/// Where what a side says stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    /// Its sign on the line, the size to the left of it and the lengths to the right (ISO 2553:2019
    /// 5.2, 5.3.1; AWS A2.4:2012 Figure 3), what is left in the tail.
    Signs,
    /// One text on the shelf of the leader, for a weld on both sides too: the joint's standard, the weld's code
    /// and then what the model knows of it (GOST 2.312-72 2.2, Fig. 5). `letters` go before a joint standard's number
    /// typed without them. A weld's symbol is ready to draw once
    /// [`WeldSettings::written`](crate::weld::WeldSettings::written) has put the first two in.
    Text { letters: &'static str },
}

impl Layout {
    /// It writes a weld as text, which needs the joint's standard and the weld's code typed.
    pub fn writes_text(self) -> bool {
        matches!(self, Self::Text { .. })
    }

    /// Its leader ends in half an arrowhead, on one side of the line (GOST 2.312-72 1.1, Fig. 1), not a whole one.
    pub fn half_arrow(self) -> bool {
        self.writes_text()
    }

    /// The all-around circle goes on a weld laid in lengths too (GOST 2.312-72 Annex 1, p. 7), not on a continuous one
    /// alone (ISO 2553:2019 4.5.2 a).
    pub fn round_in_lengths(self) -> bool {
        self.writes_text()
    }
}

impl Standard {
    /// The step a size worked out (not typed) is written to, mm ([`crate::symbol_drawing::size_step`]): a tenth in a
    /// design in inches too where it writes a text, whose sizes are in mm whatever the design's unit is.
    pub(crate) fn size_step(&self, mm_per_unit: f64) -> f64 {
        crate::symbol_drawing::size_step(if self.layout.writes_text() { 1.0 } else { mm_per_unit })
    }

    /// Whether a method of finishing set on the weld shows on `side`: by its letter past a contour sign, or in a text by the
    /// sign that the reinforcement is taken off, which a flat face alone does not order.
    pub fn shows_finishing(&self, side: &crate::symbol_drawing::WeldSide) -> bool {
        let shows = if self.layout.writes_text() { crate::symbol_drawing::reinforcement_off(side) } else { side.contour.is_some() };
        shows && !self.rules.finishing.is_empty()
    }
}

/// How the size to the left of a sign is written: what stands before and after its number.
pub struct Sizes {
    /// Before a fillet's leg.
    pub leg: &'static str,
    /// Before a fillet's throat; none: a throat has no form.
    pub throat: Option<&'static str>,
    /// Before the throat with penetration and before the nominal one after it; none: no form.
    pub deep: Option<[&'static str; 2]>,
    /// Before each of a fillet's two legs, where they differ; two written alike are one leg.
    pub unequal_legs: [&'static str; 2],
    /// Before and after a groove weld's depth.
    pub depth: [&'static str; 2],
    /// Before a plug's round hole's diameter, and before a slot's width.
    pub hole: [&'static str; 2],
}

/// How the lengths of an intermittent weld are written.
pub struct Lengths {
    /// Their count can be given beside the sign.
    pub count: bool,
    /// The signs that have how many there are in brackets outside them instead.
    pub counted_outside: &'static [Kind],
    /// The pitch is written centre to centre, as the note has it; else the clear space between two.
    pub centres: bool,
    /// The count, one length and the pitch (or the space), put together.
    pub write: fn(Option<&str>, &str, &str) -> String,
    /// The count and the spacing of spots, studs and round plugs in a row, centre to centre; none: each has
    /// its own symbol.
    pub spots: Option<fn(&str, &str) -> String>,
}

/// How lengths that lie opposite the spaces on the other side are marked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Staggered {
    /// A "Z" across the line between the length and the space.
    Zed,
    /// The other side's sign and lettering moved along the line, by this much in `g`.
    Offset(f64),
    /// The same, by this part of the sign's own width (below 0: the arrow side's stands further on).
    PartOfSign(f64),
}

const ISO_A: Standard = Standard {
    name: "iso2553_2019_a",
    // 4.7.1 A: the dashed line runs below the continuous one, whichever side is welded (Table 5, note 1)
    convention: Convention::Iso2553_2019A { identification: IdentificationLine::Below },
    limits: Family::Iso,
    layout: Layout::Signs,
    dashed: Some(IDENTIFICATION_GAP),
    arrow_side_above: false,
    sign_scale: 1.0,
    circle: 0.3,
    sign: Ok,
    sign_size: iso_sign_size,
    // Table 1 No. 19
    edge_closed: true,
    toes_sign: true,
    // a leg's z and two legs' z₁ and z₂ (5.5.1, Table 6 No. 2.3); a hole's d and a slot's c (5.6, 5.7)
    sizes: Sizes { leg: "z", throat: Some("a"), deep: Some(["s", " a"]), unequal_legs: ["z₁", " z₂"], depth: ["", ""], hole: ["d", "c"] },
    by_leg: false,
    lengths: Lengths { count: true, counted_outside: &[], centres: false, write: iso_lengths, spots: Some(iso_spots) },
    staggered: Staggered::Zed,
    tail_between: "/",
    rules: Rules::NONE,
};

/// System B: the arrow side is told by the side of the one line there is (4.7.1 B, 4.7.2.1 B).
const ISO_B: Standard = Standard { name: "iso2553_2019_b", convention: Convention::Iso2553_2019B, dashed: None, ..ISO_A };

const AWS: Standard = Standard {
    name: "aws_a2_4_2020",
    convention: Convention::AwsA2_4_2020,
    limits: Family::Aws,
    layout: Layout::Signs,
    dashed: None,
    arrow_side_above: false,
    // its SI reference geometry, scaled together; the lettering stays as the caller measures it
    sign_scale: 10.0 / 7.0,
    circle: 0.45,
    sign: aws_sign,
    sign_size: aws_sign_size,
    // A2.4:2012 Figure 46
    edge_closed: true,
    toes_sign: false,
    // one leg by the other with no brackets (8.2.2, Figure 32 (D)); the diameter sign, a slot's width alone
    // (9.2, 10.2)
    sizes: Sizes { leg: "", throat: None, deep: None, unequal_legs: ["", " × "], depth: ["(", ")"], hole: ["Ø ", ""] },
    by_leg: true,
    lengths: Lengths {
        count: false,
        // (9.6, 10.1.3, 11.4.1, 12.5, 14.4)
        counted_outside: &[Kind::Plug, Kind::Spot, Kind::ResistanceSpot, Kind::Seam, Kind::ResistanceSeam, Kind::Stake, Kind::Stud],
        centres: true,
        write: aws_lengths,
        spots: Some(aws_spots),
    },
    // half a fillet's sign, as A2.4:2012 8.4.4 draws it (measured; no number is given)
    staggered: Staggered::Offset(0.5),
    tail_between: "",
    // a line each for a groove and its back or backing weld (A2.4:2012 7.7.1 to 7.7.3)
    rules: Rules { back_run: BackRun::Lines, ..Rules::NONE },
};

/// Every standard, in the order the lists offer them.
pub const STANDARDS: &[Standard] = &[ISO_A, ISO_B, AWS, jis::JIS, gb::GB, gost::GOST];

/// Their names, in that order.
pub const NAMES: [&str; STANDARDS.len()] = {
    let mut names = [""; STANDARDS.len()];
    let mut at = 0;
    while at < names.len() {
        names[at] = STANDARDS[at].name;
        at += 1;
    }
    names
};

impl Convention {
    /// The convention of the standard saved as `name`.
    ///
    /// # Errors
    /// [`Invalid`] for a name that is none of [`STANDARDS`]: no other standard stands in for it.
    pub fn named(name: &str) -> Result<Self> {
        STANDARDS.iter().find(|standard| standard.name == name).map(|standard| standard.convention).ok_or(Invalid("unknown symbol standard"))
    }

    /// What it writes and draws by.
    pub fn standard(self) -> &'static Standard {
        match self {
            Self::Iso2553_2019A { .. } => &ISO_A,
            Self::Gost2_312_72 { .. } => &gost::GOST,
            Self::Iso2553_2019B => &ISO_B,
            Self::AwsA2_4_2020 => &AWS,
            Self::JisZ3021_2016 => &jis::JIS,
            Self::GbT324_2008 { .. } => &gb::GB,
        }
    }

    /// Which side of the reference line its dashed one runs on, where it has one.
    pub fn identification(self) -> Option<IdentificationLine> {
        match self {
            Self::Iso2553_2019A { identification } => Some(identification),
            Self::Gost2_312_72 { .. } => None,
            Self::Iso2553_2019B | Self::AwsA2_4_2020 => None,
            Self::JisZ3021_2016 => None,
            // (its two lines may change places, 324 5.2.2: drawn below, as ISO's)
            Self::GbT324_2008 { .. } => Some(IdentificationLine::Below),
        }
    }

    /// This convention for one weld: with what only some standards have a sign for, which the note
    /// ([`crate::symbol_drawing::Weld`]) does not hold. `root` is the weld's (`WeldSettings::root`), `three_sides`
    /// whether it runs round three sides of a part. The others are as they were.
    #[must_use]
    pub fn of_weld(self, root: &str, three_sides: bool) -> Self {
        match self {
            Self::GbT324_2008 { .. } => Self::GbT324_2008 { backing: Strip::of(root), three_sides },
            Self::Gost2_312_72 { .. } => Self::Gost2_312_72 { three_sides },
            other => other,
        }
    }

    /// What becomes of the weld's backing strip, where the standard has a letter for it.
    pub fn backing(self) -> Option<Strip> {
        if let Self::GbT324_2008 { backing, .. } = self { backing } else { None }
    }

    /// The weld runs round three sides of a part, and the standard has a sign for it.
    pub fn on_three_sides(self) -> bool {
        matches!(self, Self::GbT324_2008 { three_sides: true, .. } | Self::Gost2_312_72 { three_sides: true })
    }
}

impl crate::weld::WeldSettings {
    /// What its standard has no sign for of this weld, or asks beside the symbol, in words for the user.
    /// `symbol` is the one drawn, before [`crate::symbol_drawing::Weld::shown`], in a design whose length unit
    /// is `mm_per_unit` mm.
    pub fn standard_told(&self, symbol: &crate::symbol_drawing::Weld, mm_per_unit: f64) -> Vec<String> {
        let Ok(convention) = self.convention() else { return Vec::new() };
        let rules = &convention.standard().rules;
        let mut said = rules.told.map_or_else(Vec::new, |told| told(self, symbol, mm_per_unit));
        if self.three_sides && rules.drawn.three_sides.is_none() {
            said.push("it has no sign for a weld on three sides of a part: say it in the note".to_owned());
        }
        if let Some(method) = &self.finishing {
            if rules.finishing.is_empty() {
                said.push(format!("it has no letter for the finishing ({method}): say it in the note"));
            } else if rules.finishing.iter().any(|(_, letter)| !letter.is_empty())
                && [&symbol.arrow_side, &symbol.other_side].into_iter().flatten().all(|side| side.contour.is_none())
            {
                said.push(format!("the letter for the finishing ({method}) stands by a contour sign: choose a contour"));
            }
        }
        said
    }

    /// Whether [`Self::standard_told`] may tell anything, asked before a symbol is worked out for it.
    pub fn standard_tells(&self) -> bool {
        self.finishing.is_some() || self.three_sides || self.convention().is_ok_and(|convention| convention.standard().rules.told.is_some())
    }
}

/// n × l (e), e the space between two lengths (ISO 2553:2019 5.3.2.1); with no count, l (e).
fn iso_lengths(count: Option<&str>, length: &str, space: &str) -> String {
    match count {
        Some(count) => format!("{count}×{length} ({space})"),
        None => format!("{length} ({space})"),
    }
}

/// n (e), e centre to centre (ISO 2553:2019 5.6, 5.8, 5.11; Table 6 No. 3.3, 5.1, 8.1).
fn iso_spots(count: &str, spacing: &str) -> String {
    format!("{count} ({spacing})")
}

/// Length-pitch, with no count (AWS A2.4:2012 8.4.1, 8.4.2).
fn aws_lengths(_count: Option<&str>, length: &str, pitch: &str) -> String {
    format!("{length}-{pitch}")
}

/// The pitch alone, their number outside the sign (AWS A2.4:2012 9.5, 11.3, 14.3).
fn aws_spots(_count: &str, pitch: &str) -> String {
    pitch.to_owned()
}

/// AWS A2.4:2012 has no stake weld symbol: a stake weld keeps the seam's.
fn aws_sign(kind: Kind) -> Result<Kind> {
    Ok(if kind == Kind::Stake { Kind::Seam } else { kind })
}

fn v_height(g: f64) -> Result<f64> {
    crate::symbol_mark::v_groove_height(g).map_err(|_| Invalid("V groove height is out of range"))
}

fn iso_sign_size(kind: Kind, g: f64) -> Result<(f64, f64)> {
    Ok(match kind {
        Kind::Fillet => (g, g),
        Kind::SquareButt => (0.5 * g, g),
        Kind::SingleVButt => (g, v_height(g)?),
        Kind::SingleBevelButt => (0.75 * g, v_height(g)?),
        Kind::VBroadRootButt => (g, 1.3 * v_height(g)?),
        Kind::BevelBroadRootButt => (0.75 * g, 1.3 * v_height(g)?),
        Kind::SingleUButt => (g, 1.1 * g),
        Kind::SingleJButt => (0.5 * g, 1.1 * g),
        // two quarter rounds 0.75 g with 0.5 g between their feet, as ISO 2553:2019 Table 1
        // No. 8 and 9 and AWS A2.4:2012 Figure 1 draw them
        Kind::FlareVButt => (2.0 * g, 0.75 * g),
        Kind::FlareBevelButt => (1.25 * g, 0.75 * g),
        Kind::Edge => (0.6 * g, g),
        Kind::Plug | Kind::BackingStrip => (1.2 * g, 0.6 * g),
        Kind::Spot | Kind::ResistanceSpot | Kind::Seam | Kind::ResistanceSeam | Kind::Stud => (g, g),
        Kind::Stake => (0.5 * g, g),
        Kind::Surfacing => (1.6 * g, 0.4 * g),
        Kind::BackingRun | Kind::MeltThrough => (g, 0.5 * g),
    })
}

/// AWS's square, V and bevel are its own; the others are drawn as ISO's.
fn aws_sign_size(kind: Kind, g: f64) -> Result<(f64, f64)> {
    match kind {
        Kind::SquareButt => Ok((0.6 * g, 1.2 * g)),
        Kind::SingleVButt => Ok((2.0 * g, g)),
        Kind::SingleBevelButt => Ok((g, g)),
        _ => iso_sign_size(kind, g),
    }
}

#[cfg(test)]
#[path = "symbol_standard_tests.rs"]
mod tests;
