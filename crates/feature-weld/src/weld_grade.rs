//! How bad what a weld's builder says of it is (#24180 W69): the grade `weld.status` gives a weld and the
//! Weld Check view colours it by. A check of the model against the limits its builder already reads
//! ([`crate::weld_tolerance`]), with none of its own; not an inspection of the weld made.

mod lengths;
mod record;

pub use lengths::{of_ends, of_lengths, of_member};
pub use record::{BelowClass, as_tested, below_class, changed_since, counts, of_record, of_tests, words_that_count};

use crate::weld::WeldSettings;
use crate::weld_build::{WeldNotice, level};
use crate::weld_edge::EdgeNotice;
use crate::weld_fillet::FilletNotice;
use crate::weld_fillet_apart::FilletNotice as ApartNotice;
use crate::weld_spot::SpotNotice;
use crate::weld_stud::StudNotice;
use crate::weld_tolerance::{Band, Deviation, Family, Joint, Level, Sizes, tolerance};

/// A weld's grade, or one notice's: the worst wins.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Grade {
    /// Built, with nothing off.
    #[default]
    Ok,
    /// Built, but not as asked, or off a standard's value by no more than its last limit.
    Notice,
    /// Past a standard's last limit (ISO: level D's), or not built.
    Fault,
}

/// How a groove's note calls plates out of line (ISO 6520-1 no. 507).
const MISALIGNED: &str = "linear misalignment";

/// How the notes of what the user asked for himself begin: a depth that changes along the joint (W25), and pieces of
/// the path left out (W33). shortcut: known by their words; by the notice once each has a kind of its own.
const DEPTH_ALONG: &str = "the depth changes along the joint:";
const PIECES_LEFT_OUT: &str = "Pieces of the path are left out:";

/// How far the plates of a groove's note `text` are out of line, in mm, and their sizes: how thick, and whether they are the
/// walls of a tube or a hollow section, which have a row of their own. `None` for another note. shortcut: read back from the note's words, to 0.01 mm; carry the numbers in the notice when what is saved
/// of a weld's notices next changes.
fn out_of_line(text: &str) -> Option<(f64, Sizes)> {
    let number = |after: &str| text.split_once(after)?.1.split_once(" mm")?.0.parse::<f64>().ok().filter(|v| v.is_finite());
    if !text.contains(MISALIGNED) {
        return None;
    }
    let (t, tube) = number("for plates ").map(|t| (t, false)).or_else(|| Some((number("for walls ")?, true)))?;
    Some((number("offset by ")?, Sizes { t, tube, ..Sizes::default() }))
}

/// The band of plates of these `sizes` out of line, in the weld's own standard.
fn line_band(settings: &WeldSettings, sizes: Sizes) -> Option<Band> {
    settings.tolerance(Joint::Butt, Deviation::Misalignment, sizes, level(settings))
}

/// Whether a convex face `height` high is past its standard's last limit, `limit` being that of `level` for its width:
/// AWS D1.1 has the one, the ISO rows go on to level D. The notice does not say the width: it is where the row at
/// `level` reaches `limit` (at the row's most, the narrowest such, and level D's row is at its most there too).
fn past_level_d(family: Family, level: Level, height: f64, limit: f64) -> bool {
    let band = |width: f64| {
        let sizes = Sizes { b: Some(width), ..Sizes::default() };
        tolerance(family, Joint::Fillet, Deviation::Convexity, sizes, level)
    };
    let (Some(none), Some(one)) = (band(0.0), band(1.0)) else { return false };
    let grows = one.silent - none.silent;
    if family == Family::Aws || grows <= 0.0 {
        return height > limit;
    }
    band((limit - none.silent) / grows).and_then(|b| b.outside).is_some_and(|last| height > last)
}

/// One thing said of a weld: a row of the weld check.
#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    /// What it is about, in a word that stays the same (`gap`, `throat`); `notice` for one with none of its own.
    pub rule: &'static str,
    /// [`Grade::Ok`] for information, with nothing off.
    pub grade: Grade,
    /// What the model has, in `unit`, where that is one number.
    pub value: Option<f64>,
    /// The limit it was told past, in `unit`.
    pub limit: Option<f64>,
    /// `mm`, `deg`, or empty for a ratio or no number.
    pub unit: &'static str,
    /// Where the limit comes from: a standard's clause, or that none gives one.
    pub source: Option<&'static str>,
    /// The builder's words.
    pub text: String,
}

/// The source of a limit the user set on the weld in place of the standard's (`WeldSettings::tolerances`).
const OWN: &str = "set on this weld";

impl Finding {
    /// A row of no number.
    pub fn plain(rule: &'static str, grade: Grade, text: String) -> Self {
        Self { rule, grade, value: None, limit: None, unit: "", source: None, text }
    }
}

/// The grade of a built weld of `settings` whose builder told `notices`.
pub fn of_built(notices: &[WeldNotice], settings: &WeldSettings) -> Grade {
    notices.iter().map(|n| n.grade(settings)).max().unwrap_or_default()
}

impl WeldNotice {
    /// How bad this notice is for the weld of `settings`. One with no words (what only the Weld panel
    /// draws) is none, nor is one that only says how the weld is laid.
    pub fn grade(&self, settings: &WeldSettings) -> Grade {
        if self.past_last_limit(settings) {
            Grade::Fault
        } else if self.says_how_laid(settings) || self.to_string().is_empty() {
            Grade::Ok
        } else {
            Grade::Notice
        }
    }

    /// This notice as a row of the weld check on the weld of `settings`; `None` for one with no words.
    pub fn finding(&self, settings: &WeldSettings) -> Option<Finding> {
        let text = self.text().unwrap_or_else(|| self.to_string());
        if text.is_empty() {
            return None;
        }
        let plain = |rule| Finding::plain(rule, self.grade(settings), text.clone());
        let row = |rule, value: f64, limit: Option<f64>, unit, source| Finding { value: Some(value), limit, unit, source, ..plain(rule) };
        let band = |joint, deviation| settings.tolerance(joint, deviation, Sizes::default(), level(settings));
        let source = |b: Band| if b.user { OWN } else { b.source };
        // past a band that no size of the joint changes
        let past = |rule, value, unit, joint, deviation| {
            let b = band(joint, deviation);
            row(rule, value, b.map(|b| b.silent), unit, b.map(source))
        };
        Some(match self {
            Self::Fillet(n) => match n {
                FilletNotice::ConvexityPastStandard { height, limit, source, .. } => row("convexity", *height, Some(*limit), "mm", Some(*source)),
                FilletNotice::ConcavityPastStandard { throat, size, source, .. } => row("concavity", *throat, Some(*size), "mm", Some(*source)),
                FilletNotice::ToeAngleUnderStandard { degrees, least, source, .. } => row("toe_angle", *degrees, Some(*least), "deg", Some(*source)),
                FilletNotice::AngleOutsideStandard { degrees, band, source, .. } => {
                    row("angle", *degrees, Some(nearer(*band, *degrees)), "deg", Some(*source))
                }
                FilletNotice::AngleOutsidePreparation { degrees, band, source, .. } => {
                    row("preparation_angle", *degrees, Some(nearer(*band, *degrees)), "deg", Some(*source))
                }
                FilletNotice::BranchPastPrequalified { beta, limit, source, .. } => row("branch_ratio", *beta, Some(*limit), "", Some(*source)),
                FilletNotice::ThroatUnderMinimum { throat, minimum, source, .. } => row("throat", *throat, Some(*minimum), "mm", Some(*source)),
                FilletNotice::LegUnderMinimum { leg, minimum, source, .. } => row("leg", *leg, Some(*minimum), "mm", Some(*source)),
                FilletNotice::LegPastEdge { leg, limit, source, .. } => row("leg_along_edge", *leg, Some(*limit), "mm", Some(*source)),
                _ => plain("notice"),
            },
            Self::FilletApart(ApartNotice::Gap { largest, band, standard, .. }) => {
                let own = settings.tolerances.contains_key(Deviation::Gap.key());
                row("gap", *largest, Some(*band), "mm", Some(if own { OWN } else { *standard }))
            }
            Self::FilletApart(ApartNotice::StopsAtLimit { gap, limit, standard, .. }) => row("gap", *gap, Some(*limit), "mm", Some(*standard)),
            Self::FilletApart(ApartNotice::Overlap { by }) => past("overlap", *by, "mm", Joint::Fillet, Deviation::Overlap),
            Self::FaceBelowSheets { depth, limit, source, .. } => row("face_below_sheets", *depth, *limit, "mm", Some(*source)),
            Self::LargerThanParts { legs, thinner } => row("leg_over_part", *legs, Some(*thinner), "mm", Some("AWS D1.1:2025 Table 7.7 note b")),
            Self::Groove(n) => match out_of_line(&n.text).and_then(|(by, sizes)| Some((by, line_band(settings, sizes)?))) {
                Some((by, b)) => row("misalignment", by, Some(b.silent), "mm", Some(source(b))),
                None => plain("groove"),
            },
            Self::Edge(EdgeNotice::Step { by, outside }) => row("misalignment", *by, None, "mm", *outside),
            // (a tenth of the sheet, whose thickness the notice does not say)
            Self::Edge(EdgeNotice::Gap { by }) => {
                let own = settings.tolerances.get(Deviation::Gap.key()).copied();
                row("gap", *by, own, "mm", band(Joint::Edge, Deviation::Gap).map(source))
            }
            Self::Edge(EdgeNotice::Overlap { by }) => past("overlap", *by, "mm", Joint::Edge, Deviation::Overlap),
            Self::Edge(EdgeNotice::Tilt { degrees }) => past("tilt", *degrees, "deg", Joint::Edge, Deviation::Tilt),
            Self::Edge(EdgeNotice::Drift { by }) => past("drift", *by, "mm", Joint::Edge, Deviation::Drift),
            Self::Stud(StudNotice::Tilted { degrees }) => past("tilt", *degrees, "deg", Joint::Stud, Deviation::Tilt),
            Self::Stud(StudNotice::Gap { by }) => past("gap", *by, "mm", Joint::Stud, Deviation::Gap),
            Self::Stud(StudNotice::Sunk { by }) => past("overlap", *by, "mm", Joint::Stud, Deviation::Overlap),
            // (told at any gap: the limit is the one past which it is a fault)
            Self::PlugGap { gap } => {
                let b = band(Joint::Plug, Deviation::Gap);
                row("gap", *gap, b.and_then(|b| b.outside), "mm", b.map(|b| b.source))
            }
            Self::FitUp { notice, .. } => match notice {
                SpotNotice::Gap { gap, .. } => row("gap", *gap, None, "mm", None),
                SpotNotice::Overlap { overlap, .. } => row("overlap", *overlap, None, "mm", None),
                SpotNotice::Tilted { angle, .. } => row("tilt", angle.to_degrees(), None, "deg", None),
            },
            Self::SpotJoinsNothing { .. } => plain("joins_nothing"),
            Self::JointsLost { .. } => plain("joints_lost"),
            Self::Inspected(told) => match told.found.as_slice() {
                [one] => {
                    let (rule, unit) = one.rule();
                    row(rule, one.value, Some(one.past), unit, Some(told.source))
                }
                _ => Finding { source: Some(told.source), ..plain("preparation") },
            },
            _ => plain("notice"),
        })
    }

    /// Whether this only says how the weld is laid, as it should be (in passes, all round, mitred at a corner) or as the
    /// user asked: information, for a notice is what differs from what was asked or from a standard.
    fn says_how_laid(&self, settings: &WeldSettings) -> bool {
        match self {
            Self::AllAround | Self::PassesByThemselves { .. } | Self::OtherSidePasses { .. } | Self::Edge(EdgeNotice::Path(..)) => true,
            // (passes nobody asked for are not drawn)
            Self::PassesNotShown => !settings.passes_shown,
            Self::SpotRule(rule) => rule.unchecked(),
            Self::Groove(n) => n.text.starts_with(DEPTH_ALONG),
            Self::Curved(words) => words.starts_with(PIECES_LEFT_OUT),
            _ => false,
        }
    }

    /// Whether this tells of a weld past the last limit its standard gives, or of one that joins nothing. A
    /// limit no standard gives (proposed ones) is never past here.
    fn past_last_limit(&self, settings: &WeldSettings) -> bool {
        match self {
            Self::SpotJoinsNothing { .. } => true,
            Self::Fillet(n) => match n {
                FilletNotice::ConvexityPastStandard { height, limit, .. } => {
                    past_level_d(Family::of_weld(&settings.symbol_standard, settings.quality.as_deref()), level(settings), *height, *limit)
                }
                // each a throat or a leg past the one limit there is
                FilletNotice::ConcavityPastStandard { .. }
                | FilletNotice::ThroatUnderMinimum { .. }
                | FilletNotice::LegUnderMinimum { .. }
                | FilletNotice::LegPastEdge { .. } => true,
                _ => false,
            },
            // (its joint is partly bare: the gap there is past the last limit a gap has)
            Self::FilletApart(ApartNotice::StopsAtLimit { .. }) => true,
            // (short lengths of it only at any level, and the face lies so all along: ISO 5817 no. 1.14)
            Self::FaceBelowSheets { .. } => true,
            Self::Groove(n) => {
                let most = |sizes| line_band(settings, sizes).and_then(|band| band.outside);
                n.warning || out_of_line(&n.text).is_some_and(|(by, sizes)| most(sizes).is_some_and(|most| by > most + 0.005))
            }
            Self::Edge(EdgeNotice::Step { outside, .. }) => outside.is_some(),
            Self::PlugGap { gap } => settings
                .tolerance(Joint::Plug, Deviation::Gap, Sizes::default(), level(settings))
                .and_then(|band| band.outside)
                .is_some_and(|most| *gap > most),
            _ => false,
        }
    }
}

/// The end of `band` that `value`, outside it, is past.
fn nearer(band: [f64; 2], value: f64) -> f64 {
    if value < band[0] { band[0] } else { band[1] }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::weld_groove::WeldNote;

    fn weld(standard: &str, quality: Option<&str>) -> WeldSettings {
        WeldSettings { symbol_standard: standard.into(), quality: quality.map(str::to_owned), ..WeldSettings::default() }
    }

    /// A convex face 10 mm wide. ISO 5817 no. 1.10: 1 + 0.15 b = 2.5 at level C, 1 + 0.25 b = 3.5 at D.
    /// ISO 10042 no. 1.12: 1.5 + 0.15 b = 3 at C, 1.5 + 0.3 b = 4.5 at D. AWS D1.1 Table 7.9: 1/8 in, the one limit.
    #[test]
    fn a_convex_face_is_a_fault_past_level_d_only_w69() {
        let told =
            |height: f64, limit: f64| WeldNotice::Fillet(FilletNotice::ConvexityPastStandard { joint: 1, height, limit, source: "", half: None });
        let (steel, aluminium) = (weld("iso2553_2019_a", Some("ISO 5817-C")), weld("iso2553_2019_a", Some("ISO 10042-C")));
        assert_eq!([3.0, 3.6].map(|h| told(h, 2.5).grade(&steel)), [Grade::Notice, Grade::Fault]);
        assert_eq!([4.0, 4.6].map(|h| told(h, 3.0).grade(&aluminium)), [Grade::Notice, Grade::Fault]);
        assert_eq!(told(3.3, 25.4 / 8.0).grade(&weld("aws_a2_4_2020", None)), Grade::Fault);
        // 20 mm wide at level B: 1 + 0.1 b = 3, its most, and D's most, 5
        assert_eq!([4.9, 5.1].map(|h| told(h, 3.0).grade(&weld("iso2553_2019_a", Some("ISO 5817-B")))), [Grade::Notice, Grade::Fault]);
    }

    /// The worst notice is the weld's grade. A plug's gap is outside past 2 mm (AWS D1.1 7.21.1.1).
    #[test]
    fn the_worst_notice_is_the_weld_s_grade_w69() {
        let s = weld("iso2553_2019_a", None);
        let of = |notices: &[WeldNotice]| of_built(notices, &s);
        let (gap, far) = (WeldNotice::PlugGap { gap: 1.5 }, WeldNotice::PlugGap { gap: 2.5 });
        assert_eq!(of(&[]), Grade::Ok);
        assert_eq!(of(&[WeldNotice::PathLength { length: 40.0 }, WeldNotice::AllAround]), Grade::Ok);
        assert_eq!(of(&[WeldNotice::AllAround, gap.clone()]), Grade::Notice);
        assert_eq!(of(&[far, gap]), Grade::Fault);
        assert_eq!(of(&[WeldNotice::Stud(StudNotice::Gap { by: 0.4 })]), Grade::Notice, "no standard gives a limit");
        assert_eq!(of(&[WeldNotice::Edge(EdgeNotice::Step { by: 1.0, outside: None })]), Grade::Notice);
        assert_eq!(of(&[WeldNotice::Edge(EdgeNotice::Step { by: 9.0, outside: Some("ISO 5817:2023") })]), Grade::Fault);
        // 40 of 100 mm left bare, the gap there past level D's 4
        let bare = ApartNotice::StopsAtLimit { bare: 40.0, length: 100.0, gap: 5.0, limit: 4.0, standard: "ISO 5817:2023", kept: false };
        assert_eq!(of(&[WeldNotice::FilletApart(bare)]), Grade::Fault);
    }

    /// What the user asked for himself is information, in words but no notice: a depth that changes along the joint, pieces
    /// of the path left out, passes not drawn that nobody asked for. Passes asked for and pieces that could not be left out are
    /// not as asked.
    #[test]
    fn what_the_user_asked_for_is_information_w69() {
        let s = weld("iso2553_2019_a", None);
        let depths = WeldNote { text: "the depth changes along the joint: 6.00 mm at 20.00 mm, 2.00 mm at 80.00 mm".into(), warning: false };
        let no_circle = "Pieces of the path are left out: the weld does not run all the way round, so its symbol has no circle.";
        for asked in [WeldNotice::Groove(depths), WeldNotice::Curved(no_circle.into()), WeldNotice::PassesNotShown] {
            assert!(asked.grade(&s) == Grade::Ok && !asked.to_string().is_empty(), "{asked:?}");
        }
        assert_eq!(WeldNotice::PassesNotShown.grade(&WeldSettings { passes_shown: true, ..s.clone() }), Grade::Notice);
        let whole = "The pieces left out could not be cut from this weld: it is built whole.";
        assert_eq!(WeldNotice::Curved(whole.into()).grade(&s), Grade::Notice);
    }

    /// A row says the value, the limit it is past and whose limit that is: a throat of 2.8 under EN 1993-1-8's 3, a
    /// plug's gap of 2.5 past AWS D1.1's 2, faces at 130 degrees past the band's far end, 120. A gap the user allows
    /// himself is not called the standard's. What only the panel draws is no row.
    #[test]
    fn a_finding_says_the_limit_and_its_source_w69() {
        let mut s = weld("iso2553_2019_a", None);
        let read = |n: WeldNotice, s: &WeldSettings| n.finding(s).map(|f| (f.rule, f.grade, f.value, f.limit, f.unit, f.source));
        let throat = FilletNotice::ThroatUnderMinimum { joint: 1, throat: 2.8, minimum: 3.0, source: "EN 1993-1-8" };
        assert_eq!(read(WeldNotice::Fillet(throat), &s), Some(("throat", Grade::Fault, Some(2.8), Some(3.0), "mm", Some("EN 1993-1-8"))));
        let plug = read(WeldNotice::PlugGap { gap: 2.5 }, &s).unwrap();
        assert_eq!((plug.0, plug.1, plug.3), ("gap", Grade::Fault, Some(2.0)));
        assert!(plug.5.is_some_and(|source| source.contains("7.21.1.1")), "{plug:?}");
        let open = FilletNotice::AngleOutsideStandard { joint: 1, degrees: 130.0, band: [60.0, 120.0], source: "EN", zone: None };
        assert_eq!(read(WeldNotice::Fillet(open), &s), Some(("angle", Grade::Notice, Some(130.0), Some(120.0), "deg", Some("EN"))));
        let gap = || WeldNotice::FilletApart(ApartNotice::Gap { smallest: 0.0, largest: 1.5, band: 1.1, standard: "ISO", asked: 5.0, legs: 6.5 });
        assert_eq!(read(gap(), &s), Some(("gap", Grade::Notice, Some(1.5), Some(1.1), "mm", Some("ISO"))));
        s.tolerances.insert("gap".into(), 1.1);
        assert_eq!(read(gap(), &s).and_then(|r| r.5), Some(OWN));
        let bare = ApartNotice::StopsAtLimit { bare: 40.0, length: 100.0, gap: 5.0, limit: 4.0, standard: "ISO", kept: false };
        assert_eq!(read(WeldNotice::FilletApart(bare), &s), Some(("gap", Grade::Fault, Some(5.0), Some(4.0), "mm", Some("ISO"))));
        assert_eq!(read(WeldNotice::PathCloses, &s), None);
        // (W70: a web 25 thick, from 20 on; that it hangs on the design's unit is no row)
        let thick = crate::weld_inspected::pull(crate::weld_inspected::Looked::BranchThickness, 25.0, false).unwrap();
        let clause = Some("AWS D1.1:2025 4.8.3");
        assert_eq!(read(WeldNotice::Inspected(thick), &s), Some(("through_thickness", Grade::Notice, Some(25.0), Some(20.0), "mm", clause)));
        assert_eq!(read(WeldNotice::InspectedIn { inches: true }, &s), None);
        assert_eq!(read(WeldNotice::AllAround, &s).map(|r| r.1), Some(Grade::Ok), "information");
    }

    /// Plates 8 mm thick, 1.5 and 2.5 out of line: ISO 5817 level D allows 0.25 t = 2, ISO 10042 0.4 t = 3.2, AWS D1.1 only
    /// 0.1 t = 0.8. The walls of box sections go by the row for tubes: ISO 5817 no. 5072 level D 0.5 t, at most 4, AWS D1.1
    /// 10.23.1 0.2 t = 1.6. Another note of a groove is a notice, a warning (past what ISO 5817 permits at any level) a fault.
    #[test]
    fn plates_out_of_line_are_a_fault_past_their_own_standard_w69() {
        let told_of = |what: &str, by: f64, s: &WeldSettings| {
            let text = format!(
                "the {what} are offset by {by:.2} mm on the arrow side: linear misalignment (ISO 6520-1 no. 507) past ISO 5817 level B, \
                 0.80 mm for {what} 8.00 mm thick"
            );
            WeldNotice::Groove(WeldNote { text, warning: false }).grade(s)
        };
        let told = |by: f64, s: &WeldSettings| told_of("plates", by, s);
        let walls = |standard: &str| [3.5, 4.5].map(|by| told_of("walls", by, &weld(standard, Some("ISO 5817-C"))));
        assert_eq!(walls("iso2553_2019_a"), [Grade::Notice, Grade::Fault]);
        assert_eq!(walls("aws_a2_4_2020"), [Grade::Fault, Grade::Fault]);
        for (standard, quality, want) in [
            ("iso2553_2019_a", "ISO 5817-C", [Grade::Notice, Grade::Fault]),
            ("iso2553_2019_a", "ISO 10042-C", [Grade::Notice, Grade::Notice]),
            ("aws_a2_4_2020", "ISO 5817-C", [Grade::Fault, Grade::Fault]),
        ] {
            let s = weld(standard, Some(quality));
            assert_eq!([1.5, 2.5].map(|by| told(by, &s)), want, "{standard} {quality}");
        }
        let other = |warning| WeldNotice::Groove(WeldNote { text: "the root is filled through".into(), warning }).grade(&WeldSettings::default());
        assert_eq!([other(false), other(true)], [Grade::Notice, Grade::Fault]);
    }
}
