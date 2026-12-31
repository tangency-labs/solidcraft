//! Indications for edges of undefined shape (ISO 13715), independent of model edges and of where
//! they are placed: how much an edge may stand out (a burr on an outside edge, a passing on an
//! inside one) or has to be cut back (an undercut), between two limits, drawn as a right angle with
//! the limits in or beside it. The drawing's own indications ([`Indication`] saved with a view's
//! edge) and a later one on the model (#36560) share this record and its symbol.
//!
//! Records can be edited or read without validation, so [`Indication::text`] and
//! [`Indication::draw`] validate again. The sizes the symbol is drawn at are listed below with
//! their source; `docs/edge-indication.md` says what is covered and what isn't checked.

use std::f64::consts::{SQRT_2, TAU};

use serde::{Deserialize, Serialize};

use cad_values::{Seg2, Vec2};

use crate::paper::Item;
pub use crate::surface_texture::TextSlot;

/// The largest limit, in millimetres: a bound on input, not one the standard sets.
pub const MAX_LIMIT_MM: f64 = 1000.0;

/// What [`Indication::validate`] and [`Indication::draw`] refuse a limit for, so a form can say each
/// in its reader's language.
pub const OUT_OF_RANGE: &str = "a limit is above 0 and at most 1000 mm either way from the edge";
pub const OUT_OF_ORDER: &str = "the upper limit is above the lower one, counting their signs";
pub const ROUNDS_TO_ZERO: &str = "a limit rounds to zero as the drawing writes it";
pub const ROUND_TO_SAME: &str = "both limits round to the same number as the drawing writes them";

/// The symbol's line width, in text heights.
const LINE: f64 = 0.1;
/// Each leg over its outside, in text heights: the standard's sizes for 3.5 to 14 mm lettering
/// (5, 7, 10, 14 and 20 mm) are this one rounded.
const LEG: f64 = SQRT_2;
/// The clear gap between two lines or a line and a text, in text heights: two line widths.
const GAP: f64 = 2.0 * LINE;
/// From a leg's middle to a text beside it, or from the lower leg's middle to the reference line's.
const BESIDE: f64 = GAP + LINE / 2.0;
const REFERENCE: f64 = GAP + LINE;
/// How far a text past a leg's end reaches back over the leg's middle, so it stands centred on it.
const PAST: f64 = 0.35;
/// Read off the proportions figure, which gives it no number: the all-round circle's radius.
const ALL_ROUND: f64 = 0.22;
/// Our choice: from the lower limit's baseline to the upper's.
const PITCH: f64 = 1.3;

/// Which way one limit goes from the sharp edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sign {
    /// `+`: material may stand past the edge, and none may be missing.
    Plus,
    /// `−`: material has to be taken off, and none may stand past the edge.
    Minus,
    /// `±`: either way.
    Either,
}

impl Sign {
    /// As the symbol prints it: a real minus sign (U+2212), never a hyphen.
    pub fn text(self) -> &'static str {
        match self {
            Self::Plus => "+",
            Self::Minus => "−",
            Self::Either => "±",
        }
    }
}

/// How far the edge may be from sharp, in millimetres of the part.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Limits {
    /// One limit; the other is the sharp edge, or the same size the other way for [`Sign::Either`].
    One { sign: Sign, size_mm: f64 },
    /// An upper and a lower limit with their signs, neither of them zero: that is one limit.
    Two { upper_mm: f64, lower_mm: f64 },
}

/// The way the burr or the undercut goes on paper, where it matters: beside the symbol's lower leg
/// for along the paper, above its upright one for up and down it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Horizontal,
    Vertical,
}

impl Direction {
    /// The direction once the picture it belongs to has turned a quarter.
    pub fn quarter_turned(self) -> Self {
        match self {
            Self::Horizontal => Self::Vertical,
            Self::Vertical => Self::Horizontal,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Indication {
    pub limits: Limits,
    /// None leaves the direction open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<Direction>,
    /// It holds for every edge around the outline shown, not only the one pointed at.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub all_round: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("edge indication: {0}")]
pub struct Invalid(pub &'static str);

type Result<T> = std::result::Result<T, Invalid>;

fn require(ok: bool, reason: &'static str) -> Result<()> {
    if ok { Ok(()) } else { Err(Invalid(reason)) }
}

/// An indication as strokes and texts in millimetres of paper, x right and y up, with the corner of
/// its two legs at the origin.
#[derive(Clone, Debug, PartialEq)]
pub struct Symbol {
    /// The legs, the reference line under them and the all-round circle.
    pub items: Vec<Item>,
    /// The limits, the lower one first.
    pub texts: Vec<TextSlot>,
    /// Where its leader starts: the reference line's end nearer what it points at.
    pub leader_start: Vec2,
    pub width_mm: f64,
}

impl Indication {
    pub fn validate(&self) -> Result<()> {
        let size = |mm: f64| mm.is_finite() && mm > 0.0 && mm <= MAX_LIMIT_MM;
        match self.limits {
            Limits::One { size_mm, .. } => require(size(size_mm), OUT_OF_RANGE),
            Limits::Two { upper_mm, lower_mm } => {
                require(size(upper_mm.abs()) && size(lower_mm.abs()), OUT_OF_RANGE)?;
                require(upper_mm > lower_mm, OUT_OF_ORDER)
            }
        }
    }

    /// The range the edge may lie in, lower end first: past the sharp edge above zero, cut back from
    /// it below.
    pub fn range_mm(&self) -> [f64; 2] {
        match self.limits {
            Limits::One { sign: Sign::Plus, size_mm } => [0.0, size_mm],
            Limits::One { sign: Sign::Minus, size_mm } => [-size_mm, 0.0],
            Limits::One { sign: Sign::Either, size_mm } => [-size_mm, size_mm],
            Limits::Two { upper_mm, lower_mm } => [lower_mm, upper_mm],
        }
    }

    /// The whole indication in words with its stored values, for a list or a log. It isn't what the
    /// sheet prints, nor something the standard defines.
    pub fn text(&self) -> Result<String> {
        self.validate()?;
        let [lower, upper] = self.range_mm();
        let signed = |mm: f64| {
            if mm == 0.0 { "0".to_owned() } else { format!("{}{}", if mm < 0.0 { Sign::Minus } else { Sign::Plus }.text(), mm.abs()) }
        };
        let means = if lower >= 0.0 {
            "burr or passing allowed"
        } else if upper <= 0.0 {
            "undercut required"
        } else {
            "burr, passing or undercut allowed"
        };
        let mut text = format!("ISO 13715; {} to {} mm; {means}", signed(lower), signed(upper));
        match self.direction {
            Some(Direction::Horizontal) => text.push_str("; horizontal on paper"),
            Some(Direction::Vertical) => text.push_str("; vertical on paper"),
            None => {}
        }
        if self.all_round {
            text.push_str("; all round");
        }
        Ok(text)
    }

    /// The limits as the sheet prints them, the lower one first. `format_number` writes a size
    /// without its sign, and answers it with the value it reads as, in millimetres.
    fn limit_texts(&self, format_number: impl Fn(f64) -> Result<(String, f64)>) -> Result<Vec<String>> {
        self.validate()?;
        let written = |sign: Sign, size: f64| {
            let (text, reads) = format_number(size)?;
            require(reads.is_finite() && reads > 0.0, ROUNDS_TO_ZERO)?;
            require(!text.trim().is_empty() && text.len() <= 128, "a limit is written as one short number")?;
            Ok((format!("{}{text}", sign.text()), reads))
        };
        match self.limits {
            Limits::One { sign, size_mm } => Ok(vec![written(sign, size_mm)?.0]),
            Limits::Two { upper_mm, lower_mm } => {
                let signed = |mm: f64| {
                    let (text, reads) = written(if mm < 0.0 { Sign::Minus } else { Sign::Plus }, mm.abs())?;
                    Ok((text, reads.copysign(mm)))
                };
                let ((lower, low), (upper, high)) = (signed(lower_mm)?, signed(upper_mm)?);
                require(low < high, ROUND_TO_SAME)?;
                Ok(vec![lower, upper])
            }
        }
    }

    /// The symbol with lettering `height_mm` high, pointing at `target` (from the legs' corner; none
    /// while it points at nothing). `format_number` is the drawing's number format
    /// ([`Self::limit_texts`]) and `measure` a text's width at a height, both in millimetres.
    ///
    /// The leader leaves from the left end of the reference line, or from its right end for a target
    /// past it; the line then reaches under the limits, so the leader doesn't cross them.
    pub fn draw(
        &self,
        height_mm: f64,
        target: Option<Vec2>,
        format_number: impl Fn(f64) -> Result<(String, f64)>,
        mut measure: impl FnMut(&str, f64) -> f64,
    ) -> Result<Symbol> {
        let h = height_mm;
        require(h.is_finite() && (1.0..=20.0).contains(&h), "the lettering is 1 to 20 mm high")?;
        let texts = self.limit_texts(format_number)?;
        let mut width = 0.0_f64;
        for text in &texts {
            let measured = measure(text, h);
            require(measured.is_finite() && measured > 0.0 && measured <= 1000.0, "a limit's text is measured, and at most 1000 mm wide")?;
            width = width.max(measured);
        }
        // To the legs' ends from their corner, both on their middles.
        let leg = (LEG - LINE / 2.0) * h;
        let text_x = match self.direction {
            None => BESIDE * h,
            Some(Direction::Horizontal) => leg + GAP * h,
            Some(Direction::Vertical) => -PAST * h,
        };
        let covered = leg.max(text_x + width);
        let on_right = target.is_some_and(|target| target.x > covered);
        let text_y = match self.direction {
            None => BESIDE * h,
            // Lifted clear of the reference line once that reaches under it.
            Some(Direction::Horizontal) if on_right => (BESIDE - REFERENCE) * h,
            Some(Direction::Horizontal) => -PAST * h,
            Some(Direction::Vertical) => leg + GAP * h,
        };
        // The all-round circle, at the leader's end of the line, stands clear of the limits too.
        let clear = if self.all_round { (ALL_ROUND + GAP) * h } else { 0.0 };
        let [left, right] = if on_right { [0.0, covered + clear] } else { [-REFERENCE * h, leg] };
        let reference_y = -REFERENCE * h;
        let leader_start = Vec2::new(if on_right { right } else { left }, reference_y);
        let width_mm = LINE * h;
        let stroke = |path: Vec<Seg2>, closed: bool| Item::Stroke { path, closed, width_mm, pattern: None };
        let mut items = vec![
            // One stroke, so the corner is mitred.
            stroke(vec![Seg2::Line { a: Vec2::new(0.0, leg), b: Vec2::ZERO }, Seg2::Line { a: Vec2::ZERO, b: Vec2::new(leg, 0.0) }], false),
            stroke(vec![Seg2::Line { a: Vec2::new(left, reference_y), b: Vec2::new(right, reference_y) }], false),
        ];
        if self.all_round {
            items.push(stroke(vec![Seg2::Arc { center: leader_start, radius: ALL_ROUND * h, start: 0.0, sweep: TAU }], true));
        }
        let texts = texts
            .into_iter()
            .enumerate()
            .map(|(line, text)| TextSlot { text, baseline_mm: Vec2::new(text_x, text_y + line as f64 * PITCH * h), height_mm: h })
            .collect();
        Ok(Symbol { items, texts, leader_start, width_mm })
    }
}

#[cfg(test)]
#[path = "edge_indication_tests.rs"]
mod tests;
