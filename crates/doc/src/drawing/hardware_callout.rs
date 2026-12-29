//! A hardware callout (#20112): a note whose text reads a press-in hardware record, "4× FLUSH NUT M5"
//! or "2× STUD M4 × 10", so it follows the record when the model changes.
//!
//! - **The reference** ([`HardwareRef`]) names a Hole feature that carries hardware and one of its
//!   holes by its place among the feature's holes (a pattern or a mirror makes copies), by persistent ids
//!   only. It is where the callout's leader ends on a flat pattern view; on a folded view the leader
//!   ends where the note's anchor points.
//! - **The reading** ([`read`]) is what the evaluated sheets say now: the hardware's kind, thread and
//!   length, and how many holes of that hardware the sheet still has. No hole left (the feature is
//!   gone, suppressed, changed to a plain hole, or a later feature cut the hole away), or none at the
//!   place, is lost: the callout keeps its saved text and is never moved to another hole.
//! - **The text** ([`text`]) is written with the hole callout's style ([`super::hole_callout::TextStyle`]):
//!   its count form, its length formatter and its capitals, so a tapped hole and a hardware hole read alike.

use cad_values::Vec3;
use serde::{Deserialize, Serialize};

use super::hole_callout::{CountPlace, TextStyle};
use crate::hardware_catalog::HardwareKind;
use crate::{DocError, Result, SurfaceSheets, display_units};

/// The most holes a hardware reference may count in (the feature's own limit, as a hole callout's).
pub const MAX_COPIES: u32 = 10_000;

/// One press-in hardware hole, by persistent ids.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HardwareRef {
    /// The Hole feature's id.
    pub feature: u64,
    /// Which of the feature's holes, from 0, in the order the flat pattern lists them.
    #[serde(default)]
    pub copy: u32,
}

impl HardwareRef {
    /// Refuses a copy number no feature could have.
    pub fn validate(&self) -> Result<()> {
        if self.copy >= MAX_COPIES {
            return Err(DocError::Invalid(format!("a hardware callout's copy is 0 to {}", MAX_COPIES - 1)));
        }
        Ok(())
    }
}

/// What the sheets say of a hardware reference now.
#[derive(Clone, Debug, PartialEq)]
pub struct Hardware {
    /// The sheet metal body the hole is in.
    pub body: String,
    pub kind: HardwareKind,
    /// The thread as written (`M5`).
    pub thread: String,
    /// A stud's or standoff's length (mm); none for a nut.
    pub length: Option<f64>,
    /// How many holes of this hardware its sheet has.
    pub count: usize,
}

/// What the evaluated `sheets` say of `hole`, or why it is lost. The count is every hole of the same
/// sheet with the same kind, thread and length: a pattern's or a mirror's copies are holes of their own
/// feature, and a callout reads "4×" for all the hardware a shop fits alike.
pub fn read(sheets: &SurfaceSheets, hole: &HardwareRef) -> std::result::Result<Hardware, String> {
    let mut any = false;
    for sheet in sheets {
        any |= sheet.hardware.iter().any(|h| h.feature == hole.feature);
        let holes = sheet.hardware_holes();
        if let Some((h, _)) = sheet.hardware_copies().into_iter().find(|(h, copy)| h.feature == hole.feature && *copy == hole.copy) {
            return Ok(Hardware {
                body: sheet.body.clone(),
                kind: h.kind,
                thread: h.thread.clone(),
                length: h.length,
                count: holes.iter().filter(|o| o.kind == h.kind && o.thread == h.thread && o.length == h.length).count(),
            });
        }
    }
    Err(if any { format!("the feature has no hardware hole {} now", hole.copy) } else { "the feature has no press-in hardware hole now".into() })
}

/// A point on each circular edge (one on each face of the sheet) of the hole `hole` names, in the design's
/// frame as the sheet is folded, found as [`read`] finds the hole: the way to name the hole's edge on a
/// view of the model. Refused when the hole is in no flat panel (a bend).
pub fn edge_points(sheets: &SurfaceSheets, hole: &HardwareRef) -> std::result::Result<[Vec3; 2], String> {
    for sheet in sheets {
        // `hardware_copies` lists the holes in `hardware_edge_points`' order.
        let at = sheet.hardware_copies().iter().position(|(h, copy)| h.feature == hole.feature && *copy == hole.copy);
        if let Some(at) = at {
            return sheet
                .hardware_edge_points()
                .get(at)
                .copied()
                .flatten()
                .ok_or_else(|| "the hole's edge is not on a flat panel of the folded sheet".to_string());
        }
    }
    Err("the feature has no press-in hardware hole now".into())
}

/// The text of `h`, one line: the count when more than one (before or after, as the style puts a hole
/// callout's), `name`, what the drawing calls its kind in capitals, the thread, and a stud's or standoff's
/// length after a `×`. A length in whole millimetres has no decimals, as a size in a catalogue is
/// written; any other length has the style's.
pub fn text(h: &Hardware, name: &str, style: &TextStyle) -> Result<Vec<String>> {
    style.validate()?;
    let (count, after) = match (h.count > 1, style.count) {
        (false, _) => (String::new(), String::new()),
        (true, CountPlace::Before) => (format!("{}{} ", h.count, style.repeat.sign()), String::new()),
        (true, CountPlace::After) => (String::new(), format!(" (x{})", h.count)),
    };
    let length = match h.length.filter(|_| h.kind.has_length()) {
        Some(mm) => {
            let whole = style.units == "mm" && (mm - mm.round()).abs() < 1e-9;
            let decimals = if whole { 0 } else { style.decimals };
            format!(" × {}", style.marker.written(&display_units::length_number(mm, &style.units, decimals)))
        }
        None => String::new(),
    };
    let thread = style.marker.written(&h.thread);
    Ok(vec![format!("{count}{name} {thread}{length}{after}")])
}

/// The name of `kind` on a drawing in `language` (its primary subtag), in capitals, as it was before the
/// name was a drawing message (#22084): German's, and English for any other language. What a drawing
/// saved before still prints, and what prints where no catalog has the message (the command line).
pub fn saved_name(kind: HardwareKind, language: &str) -> &'static str {
    let primary = language.split('-').next().unwrap_or_default().to_ascii_lowercase();
    match (primary.as_str(), kind) {
        ("de", HardwareKind::Nut) => "EINPRESSMUTTER",
        ("de", HardwareKind::FlushNut) => "BÜNDIGE EINPRESSMUTTER",
        ("de", HardwareKind::Stud) => "EINPRESSBOLZEN",
        ("de", HardwareKind::Standoff) => "EINPRESS-DISTANZBOLZEN",
        (_, HardwareKind::Nut) => "NUT",
        (_, HardwareKind::FlushNut) => "FLUSH NUT",
        (_, HardwareKind::Stud) => "STUD",
        (_, HardwareKind::Standoff) => "STANDOFF",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::display_units::DecimalMarker;
    use crate::tolerance::Repeat;

    fn style() -> TextStyle {
        TextStyle {
            units: "mm".into(),
            decimals: 2,
            language: "en".into(),
            count: Default::default(),
            marker: DecimalMarker::Point,
            repeat: Repeat::Times,
            through: "THRU".into(),
        }
    }

    fn hardware(kind: HardwareKind, length: Option<f64>, count: usize) -> Hardware {
        Hardware { body: "Plate".into(), kind, thread: "M4".into(), length, count }
    }

    /// `h`'s text with the name an older drawing gives it in the style's language.
    fn said(h: &Hardware, style: &TextStyle) -> Vec<String> {
        text(h, saved_name(h.kind, &style.language), style).unwrap()
    }

    #[test]
    fn text_has_the_count_the_kind_the_thread_and_a_length() {
        let nuts = Hardware { thread: "M5".into(), ..hardware(HardwareKind::FlushNut, None, 4) };
        assert_eq!(said(&nuts, &style()), ["4× FLUSH NUT M5"]);
        assert_eq!(said(&hardware(HardwareKind::Stud, Some(10.0), 2), &style()), ["2× STUD M4 × 10"]);
        assert_eq!(said(&hardware(HardwareKind::Standoff, Some(6.35), 1), &style()), ["STANDOFF M4 × 6.35"]);
        let bad = TextStyle { units: "furlong".into(), ..style() };
        assert!(text(&nuts, "FLUSH NUT", &bad).is_err());
    }

    /// The name follows the drawing's language as a hole callout's words do, and the count goes where
    /// the style puts a hole callout's.
    #[test]
    fn the_name_follows_the_language_and_the_count_its_place() {
        let nuts = Hardware { thread: "M5".into(), ..hardware(HardwareKind::FlushNut, None, 2) };
        let de = TextStyle { language: "de-DE".into(), ..style() };
        assert_eq!(said(&nuts, &de), ["2× BÜNDIGE EINPRESSMUTTER M5"]);
        // A language without its own words yet is written in English.
        assert_eq!(said(&nuts, &TextStyle { language: "ja".into(), ..style() }), ["2× FLUSH NUT M5"]);
        let after = TextStyle { count: CountPlace::After, ..style() };
        assert_eq!(said(&nuts, &after), ["FLUSH NUT M5 (x2)"]);
        let stud = hardware(HardwareKind::Stud, Some(10.0), 1);
        assert_eq!(said(&stud, &de), ["EINPRESSBOLZEN M4 × 10"]);
    }

    /// A comma drawing writes a length's and a thread's decimals with a comma, as its hole
    /// callouts and dimensions (#22084).
    #[test]
    fn a_comma_drawing_writes_a_lengths_and_a_threads_decimals_with_a_comma() {
        let comma = TextStyle { marker: DecimalMarker::Comma, ..style() };
        assert_eq!(said(&hardware(HardwareKind::Standoff, Some(6.35), 1), &comma), ["STANDOFF M4 × 6,35"]);
        let fine = Hardware { thread: "M3.5x0.6".into(), ..hardware(HardwareKind::Stud, Some(10.0), 2) };
        assert_eq!(said(&fine, &comma), ["2× STUD M3,5x0,6 × 10"]);
        assert_eq!(said(&fine, &style()), ["2× STUD M3.5x0.6 × 10"]);
    }

    #[test]
    fn a_copy_past_the_limit_is_refused() {
        assert!(HardwareRef { feature: 3, copy: MAX_COPIES }.validate().is_err());
        assert!(HardwareRef { feature: 3, copy: 0 }.validate().is_ok());
    }

    #[test]
    fn no_sheets_means_lost() {
        assert!(read(&SurfaceSheets::default(), &HardwareRef { feature: 3, copy: 0 }).is_err());
    }
}
