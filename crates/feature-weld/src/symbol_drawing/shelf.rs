//! A weld written as text on the shelf of its leader ([`Layout::Text`]), as GOST 2.312-72 has it (2.2,
//! Fig. 5): the joint's standard and the weld's code, a fillet's leg behind its sign, then the lengths
//! or the spots with their pitch, a hyphen between two parts and none for a part left out. It stands on
//! the shelf for the side the leader is drawn from and under it for the far one (2.4, Fig. 7). Round the
//! joint and made on site are marked on the knee; the finish follows the text with no hyphen.
//!
//! The standard and the code are the head of the text: [`crate::weld::WeldSettings::written`] puts them
//! in the note's tail, which no other part of the text has ([`Weld::shown`] takes the tail off). A note
//! without them is an error, and so is a weld the standard has no form for: a shelf left bare, or a text
//! with a part missing, says something else there (2.3, 2.8).

use super::{
    Contour, Convention, Drawing, Invalid, Kind, MIN_DIMENSION_MM, Result, Side, Size, Style, Text, TextRole, Weld, WeldSide, callout, line, require,
    stroke,
};
use crate::symbol_standard::Staggered;
use cad_values::{Seg2, Vec2};

/// The sign before a fillet's leg in plain characters: a right angle, its upright on the left.
pub const LEG_SIGN: char = '◺';

/// The room between the shelf and what stands on it, and before and after the text, in lettering heights.
const ROOM: f64 = 0.25;
/// The room on either side of a sign inside the text, in lettering heights.
const BESIDE: f64 = 0.12;
/// How far the stroke of lengths in a chain runs along, as a part of its height: about 60 degrees
/// (GOST 2.312-72 2.1, table).
const CHAIN: f64 = 0.577_350_269_189_625_8;

/// One piece of the text, in reading order.
enum Piece {
    Text(TextRole, String),
    /// The sign before a fillet's leg.
    Leg,
    /// Between a length and its pitch: lengths opposite each other, or on one side.
    Chain,
    /// The same, for lengths opposite the spaces on the other side.
    Staggered,
}

/// Whether `side` has a flat face that says its reinforcement is off. Only what has a reinforcement can have it taken
/// off, and a fillet's, an edge weld's or a plug's flat face has not. (The face over a groove is the fillet's on it.)
pub(crate) fn reinforcement_off(side: &WeldSide) -> bool {
    let laid_flat = matches!(side.kind, Kind::Fillet | Kind::Edge | Kind::Plug) || side.fillet.is_some();
    side.contour == Some(Contour::Flush) && !laid_flat
}

/// The finish `side` of a note asks for by a sign. A flat face that nobody orders finished is taken off the note before
/// ([`crate::weld::WeldSettings::written`]).
fn finish(side: &WeldSide) -> Option<Contour> {
    side.contour.filter(|contour| *contour != Contour::Flush || reinforcement_off(side))
}

impl Weld {
    /// The side the one text is written for, and what is made there: the weld's own, or the arrow side of a
    /// weld on both. A backing run, a backing strip or a root reinforcement is no weld of its own: the code says it.
    fn written_side(&self) -> Result<(Side, &WeldSide)> {
        let made = |side: &&WeldSide| !matches!(side.kind, Kind::BackingRun | Kind::BackingStrip | Kind::MeltThrough);
        match (self.arrow_side.as_ref().filter(made), self.other_side.as_ref().filter(made)) {
            (Some(arrow), Some(other)) => {
                // (a groove's shape and depth are the code's to say, and one code says both sides)
                let one_code = arrow.kind.is_butt() && other.kind.is_butt();
                let alike = one_code || (arrow.kind == other.kind && arrow.size == other.size);
                require(
                    alike && arrow.length_mm == other.length_mm && arrow.intermittent == other.intermittent,
                    "two sides that differ have no form in this standard: make them two welds",
                )?;
                Ok((Side::Arrow, arrow))
            }
            (Some(arrow), None) => Ok((Side::Arrow, arrow)),
            (None, Some(other)) => Ok((Side::Other, other)),
            (None, None) => Err(Invalid("tack welds and a hole welded shut have no form in this standard; say them in the drawing's notes")),
        }
    }

    /// The leg of a fillet laid over a groove, which the text of a groove weld has too (2.2, Fig. 5; p. 6, a
    /// bevelled corner weld: "ГОСТ 15164-78-У2-ШЭ-◺22"); empty where there is none.
    fn leg_over_groove(&self, convention: Convention, format_number: &impl Fn(f64) -> Result<(String, f64)>) -> Result<String> {
        let [arrow, other] = [&self.arrow_side, &self.other_side].map(|side| side.as_ref().and_then(|side| side.fillet));
        require(
            arrow.is_none() || other.is_none() || arrow == other,
            "two different fillets over one groove weld have no form in this standard: make them two welds",
        )?;
        let Some(size) = arrow.or(other) else { return Ok(String::new()) };
        let fillet = WeldSide {
            kind: Kind::Fillet,
            size: Some(size),
            groove_depth_mm: None,
            length_mm: None,
            intermittent: None,
            contour: None,
            gap_mm: None,
            angle_deg: None,
            fillet: None,
        };
        Ok(callout(&fillet, convention, format_number)?.0)
    }

    /// The text piece by piece, and the side it is written for.
    fn pieces(&self, convention: Convention, format_number: &impl Fn(f64) -> Result<(String, f64)>) -> Result<(Side, Vec<Piece>)> {
        let standard = convention.standard();
        let (side, weld) = self.written_side()?;
        (standard.sign)(weld.kind)?;
        let joint = self.tail.as_deref().ok_or(Invalid("the joint standard's number and the weld code are not given"))?;
        let size = match weld.size {
            Some(Size::UnequalLegs { first_mm, second_mm }) => {
                require((first_mm - second_mm).abs() < MIN_DIMENSION_MM, "a fillet with two different legs has no form in this standard")?;
                Some(Size::Leg(first_mm))
            }
            size => size,
        };
        let weld = &WeldSide { size, ..weld.clone() };
        let staggered = self.is_staggered() && standard.staggered == Staggered::Zed;
        let (size, lengths) = callout(weld, convention, format_number)?;
        let row = weld.intermittent.is_some();
        require(!row || weld.kind.is_spot() || weld.length_mm.is_some(), "holes in a row have no form in this standard; give each a symbol")?;
        // a spot's diameter and a resistance seam's width go before the lengths; no other weld has a size of
        // that kind, and a continuous one no length (2.2, Fig. 5)
        let (leg, before) = match weld.kind {
            Kind::Fillet => (size, String::new()),
            Kind::Spot | Kind::ResistanceSpot => {
                require(!size.is_empty(), "the diameter of the spot is not given")?;
                (String::new(), size)
            }
            Kind::ResistanceSeam => {
                require(!size.is_empty(), "the width of the seam is not given")?;
                require(!staggered, "a staggered resistance seam has no form in this standard")?;
                (String::new(), if row { format!("{size}\u{d7}") } else { size })
            }
            _ => (self.leg_over_groove(convention, format_number)?, String::new()),
        };
        let first = if before.is_empty() { TextRole::Length(side) } else { TextRole::Size(side) };
        let last = if row { before + &lengths } else { before };
        let hyphen = |text: &str, more: bool| if more { format!("{text}-") } else { text.to_owned() };
        let mut pieces = vec![Piece::Text(TextRole::Tail, hyphen(joint, !(leg.is_empty() && last.is_empty())))];
        if !leg.is_empty() {
            pieces.push(Piece::Leg);
            pieces.push(Piece::Text(TextRole::Size(side), hyphen(&leg, !last.is_empty())));
        }
        match last.split_once('/') {
            Some((length, pitch)) => pieces.extend([
                Piece::Text(first, length.to_owned()),
                if staggered { Piece::Staggered } else { Piece::Chain },
                Piece::Text(TextRole::Length(side), pitch.to_owned()),
            ]),
            None if !last.is_empty() => pieces.push(Piece::Text(first, last)),
            None => {}
        }
        Ok((side, pieces))
    }

    /// The text in plain characters, as the lists give it: "ГОСТ 14806-80-Т3-◺6-50Z100". The signs on the
    /// knee and the finish are the drawing's alone.
    ///
    /// # Errors
    /// [`Invalid`] where `convention` draws signs and writes no text, and for all this drawing refuses.
    pub fn shelf_text(&self, convention: Convention, format_number: impl Fn(f64) -> Result<(String, f64)>) -> Result<String> {
        let layout = convention.standard().layout;
        require(layout.writes_text(), "this standard draws a weld as signs and writes no text")?;
        self.valid(layout.round_in_lengths())?;
        let (_, pieces) = self.pieces(convention, &format_number)?;
        let plain = |piece: Piece| match piece {
            Piece::Text(_, text) => text,
            Piece::Leg => LEG_SIGN.to_string(),
            Piece::Chain => "/".to_owned(),
            Piece::Staggered => "Z".to_owned(),
        };
        Ok(pieces.into_iter().map(plain).collect())
    }

    /// [`Layout::Text`](crate::symbol_standard::Layout::Text): the shelf from the knee on, the text and the
    /// signs, all in the one thin line (2.1). The signs are as high as the digits.
    pub(super) fn on_the_shelf(
        &self,
        convention: Convention,
        style: Style,
        format_number: &impl Fn(f64) -> Result<(String, f64)>,
        mut measure: impl FnMut(&str, f64) -> f64,
    ) -> Result<Drawing> {
        let Style { height_mm: h, width_mm: d } = style;
        let standard = convention.standard();
        let own = &standard.rules.drawn;
        let g = h * standard.sign_scale;
        let round_radius = if self.all_round { standard.circle * g } else { 0.0 };
        let (side, pieces) = self.pieces(convention, format_number)?;
        let above = |side: Side| (side == Side::Arrow) == standard.arrow_side_above;
        // (nothing in the text is turned over under the shelf)
        let foot = if above(side) { ROOM * h } else { -ROOM * h - g };
        let mut drawing = Drawing { convention, items: Vec::new(), text: Vec::new(), reference_length_mm: 0.0 };
        let mut x = round_radius + ROOM * h;
        for piece in pieces {
            let at = x + BESIDE * h;
            let wide = match piece {
                Piece::Text(role, text) => {
                    let width = measure(&text, h);
                    require(width.is_finite() && width > 0.0 && width <= 1000.0, "text metric must be finite, positive and at most 1000 mm")?;
                    drawing.text.push(Text { role, text, baseline: Vec2::new(x, foot), height_mm: h, width_mm: width });
                    x += width;
                    continue;
                }
                Piece::Leg => {
                    let sign = (standard.sign)(Kind::Fillet)?;
                    let (width, height) = (standard.sign_size)(sign, g)?;
                    (own.signs)(&mut drawing.items, sign, at, foot, width, height, d);
                    width
                }
                Piece::Chain => {
                    stroke(&mut drawing.items, vec![line(at, foot, at + CHAIN * g, foot + g)], false, d);
                    CHAIN * g
                }
                Piece::Staggered => {
                    let [high, lean, arm] = own.zed.map(|part| part * g);
                    let (end, top) = (at + 2.0 * lean, foot + 2.0 * high);
                    let path = vec![line(end - arm, top, end, top), line(end, top, at, foot), line(at, foot, at + arm, foot)];
                    stroke(&mut drawing.items, path, false, d);
                    2.0 * lean
                }
            };
            x = at + wide + BESIDE * h;
        }
        // round three sides: a bracket behind the text, on its side of the shelf (p. 8)
        if let Some([from, wide, high]) = own.three_sides.filter(|_| convention.on_three_sides() && !self.all_round) {
            let (left, end, top) = (x + from * g, x + (from + wide) * g, foot + high * g);
            stroke(&mut drawing.items, vec![line(left, foot, end, foot), line(end, foot, end, top), line(end, top, left, top)], false, d);
            x = end;
        }
        // the finish of each side on its own side of the shelf (2.1, table; p. 6)
        let mut finished = 0.0;
        for (side, weld) in [(Side::Arrow, &self.arrow_side), (Side::Other, &self.other_side)] {
            let (Some(weld), Some(marks)) = (weld, &own.contours) else { continue };
            let Some(contour) = finish(weld) else { continue };
            let wide = (marks.room)(contour) * g;
            if wide <= 0.0 {
                continue;
            }
            let up = if above(side) { 1.0 } else { -1.0 };
            (marks.draw)(&mut drawing.items, contour, weld.kind, [x + 2.0 * ROOM * h, up * ROOM * h, wide, up * g], g, d);
            finished = f64::max(finished, 2.0 * ROOM * h + wide);
        }
        let end = x + finished + ROOM * h;
        stroke(&mut drawing.items, vec![line(0.0, 0.0, end, 0.0)], false, d);
        drawing.reference_length_mm = end;
        if self.all_round {
            let circle = Seg2::Arc { center: Vec2::ZERO, radius: round_radius, start: 0.0, sweep: std::f64::consts::TAU };
            stroke(&mut drawing.items, vec![circle], true, d);
        }
        if self.field {
            (own.flag)(&mut drawing.items, round_radius, 0.0, g, d);
        }
        Ok(drawing)
    }
}

#[cfg(test)]
#[path = "shelf_tests.rs"]
mod tests;
