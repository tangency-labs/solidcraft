//! What the weld check says of the lengths a fillet is laid in (T253): the gaps between them and how long each is. How a
//! member is loaded is not known here, so each row says which load its limit is for, and none is worse than a notice.

use super::{Finding, Grade};
use crate::weld::WeldSettings;
use crate::weld_build::row_read::{SideRow, member_width, sides};
use crate::weld_build::{WeldNotice, path_closes, side_paths};
use crate::weld_fillet::{MIN_THROAT_PARTS, row_spans};
use crate::weld_tolerance::Family;
use solidcraft_kernel::Body;

/// The gap in a member in tension, the same in both editions.
const EN_GAP: &str = "EN 1993-1-8:2005 4.3.2.2(2), Figure 4.1, EN 1993-1-8:2024 6.3.2.3(4), Figure 6.2";
/// The gap in a member in compression or shear: 12 times the thickness in the 2005 edition alone. The 2024 edition multiplies that by
/// √(235/fy), so it asks for less in steel above 235 N/mm² (9.8 times in S355). The steel's strength is not known here: it is said.
const EN_GAP_PRESSED: &str = "EN 1993-1-8:2005 4.3.2.2(2), Figure 4.1";
const EN_ENDS: &str = "EN 1993-1-8:2005 4.3.2.2(4), EN 1993-1-8:2024 6.3.2.3(2)";
const EN_MEMBER: &str = "EN 1993-1-8:2005 4.3.2.2(5), Figure 4.1, EN 1993-1-8:2024 6.3.2.3(4), Figure 6.2";
const EN_LENGTH: &str = "EN 1993-1-8:2005 4.5.1(2), EN 1993-1-8:2024 6.5.1(2)";
const AWS_GAP: &str = "AWS D1.1:2025 4.13.2.1";
const AWS_LENGTH: &str = "AWS D1.1:2025 4.5.2.4";

/// Rounded lengths (a design in inches) meet a limit.
const READ: f64 = 0.005;

/// The rows on the lengths of the fillet `settings`, its thinner part `thinner` thick (mm, `None`: not read). None for an
/// aluminium weld (both standards are for steel), nor in an ISO document on parts under 4 mm (EN 1993-1-8:2005 4.1(1)).
pub fn of_lengths(settings: &WeldSettings, thinner: Option<f64>) -> Vec<Finding> {
    if settings.weld_type != "fillet" {
        return Vec::new();
    }
    let family = settings.family();
    let aws = match family {
        Family::IsoAluminium => return Vec::new(),
        Family::Iso if thinner.is_some_and(|t| t < MIN_THROAT_PARTS - READ) => return Vec::new(),
        Family::Iso => false,
        Family::Aws | Family::AwsInch => true,
    };
    let sides = sides(settings);
    let laid: Vec<Vec<[f64; 2]>> = sides.iter().flatten().map(lengths).collect();
    let mut found = Vec::new();
    let intermittent = sides.iter().flatten().any(|side| side.intermittent);
    // (a side welded along the whole joint leaves no gap)
    if intermittent && laid.len() == sides.len() {
        let gap = widest_gap(laid.concat());
        found.extend(if aws { aws_gap(family, gap, thinner) } else { en_gap(gap, thinner) });
    }
    let short = sides.iter().flatten().zip(&laid).filter_map(|(side, laid)| if aws { aws_length(family, side, laid) } else { en_length(side, laid) });
    // the side that falls short by most
    found.extend(short.max_by(|a, b| under(a).total_cmp(&under(b))));
    found
}

/// The row on the ends of the intermittent fillet `settings`, built with `notices`: "there should always be a length of weld
/// at each end of the part connected", on either side of it. Judged along its longest joint. None for a ring, which has no
/// ends, nor for a From/To, beside which another weld may lie; else as [`of_lengths`]. AWS D1.1 has no such rule there.
pub fn of_ends(settings: &WeldSettings, thinner: Option<f64>, notices: &[WeldNotice]) -> Option<Finding> {
    let (joint, laid) = laid_on(settings, thinner, notices)?;
    let laid: Vec<[f64; 2]> = laid.concat();
    let first = laid.iter().map(|own| own[0]).reduce(f64::min)?;
    let last = joint - laid.iter().map(|own| own[1]).reduce(f64::max)?;
    let bare = first.max(last);
    if bare <= READ {
        return None;
    }
    let ends = if first.min(last) > READ { "either end" } else { "one end" };
    let text = format!(
        "No length of the intermittent weld lies at {ends} of the part: {bare:.2} mm are bare there. There should always be one at each end of \
         the part connected ({EN_ENDS}). A notice only, the weld is not changed for it."
    );
    Some(row("intermittent_ends", bare, 0.0, EN_ENDS, text))
}

/// The row on the end lengths of a built-up member ([`member_width`]): "a continuous fillet weld should be provided on each
/// side of the plate for a length at each end equal to at least three-quarters of the width of the narrower plate
/// concerned". None as for [`of_ends`]. A weld of one side is judged on that side: another may lie on the other.
pub fn of_member(settings: &WeldSettings, thinner: Option<f64>, parts: &[(&str, &Body)], notices: &[WeldNotice]) -> Option<Finding> {
    let (joint, laid) = laid_on(settings, thinner, notices)?;
    let width = member_width(settings, parts, joint)?;
    let (least, shortest) = (0.75 * width, shortest_end(&laid, joint)?);
    if shortest >= least - READ {
        return None;
    }
    let text = format!(
        "Both plates run the whole length of the weld, as in a built-up member: there a continuous length of at least {least:.2} mm should lie at \
         each end on each side, three quarters of the narrower plate's width of {width:.2} mm ({EN_MEMBER}); the shortest here is {shortest:.2} mm. \
         A notice only, the weld is not changed for it."
    );
    Some(row("member_ends", shortest, least, EN_MEMBER, text))
}

/// How long the joint of the intermittent fillet `settings` is, and where on it each side's lengths lie. `None` where
/// [`of_ends`] judges nothing, and with a side welded along the whole joint, which has weld at both ends.
fn laid_on(settings: &WeldSettings, thinner: Option<f64>, notices: &[WeldNotice]) -> Option<(f64, Vec<Vec<[f64; 2]>>)> {
    let thin = thinner.is_some_and(|t| t < MIN_THROAT_PARTS - READ);
    if settings.weld_type != "fillet" || settings.family() != Family::Iso || thin || path_closes(notices) {
        return None;
    }
    let joint = *side_paths(notices).first()?;
    let rows: Vec<SideRow> = sides(settings).into_iter().collect::<Option<_>>()?;
    if !rows.iter().any(|side| side.intermittent) || rows.iter().any(|side| side.row.reach.is_some()) {
        return None;
    }
    let spans = rows.iter().filter_map(|side| row_spans(&side.row, joint, 1, &mut Vec::new()).ok());
    let laid = spans.map(|side| side.into_iter().filter(|one| !one.skip).map(|one| one.span.map(|at| at * joint)).collect()).collect();
    Some((joint, laid))
}

/// The shortest length of weld at an end of a joint, of all the sides `laid` on it: 0 where a side leaves an end bare.
fn shortest_end(laid: &[Vec<[f64; 2]>], joint: f64) -> Option<f64> {
    let at_end = |side: &Vec<[f64; 2]>| {
        let long = |own: &&[f64; 2]| own[1] - own[0];
        let first = side.iter().filter(|own| own[0] <= READ).map(|own| long(&own)).fold(0.0, f64::max);
        let last = side.iter().filter(|own| own[1] >= joint - READ).map(|own| long(&own)).fold(0.0, f64::max);
        first.min(last)
    };
    laid.iter().map(at_end).reduce(f64::min)
}

fn under(row: &Finding) -> f64 {
    row.limit.unwrap_or_default() - row.value.unwrap_or_default()
}

/// Where the lengths of `side` that are built start and end (mm from the joint's start), as set, on a joint that has room
/// for all of them.
fn lengths(side: &SideRow) -> Vec<[f64; 2]> {
    let row = &side.row;
    let last = row.offset + f64::from(row.count) * row.pitch + row.length;
    let far = row.sections.iter().map(|own| own.start.unwrap_or(last) + own.length.unwrap_or(row.length)).fold(last, f64::max);
    let laid = row_spans(row, far, 1, &mut Vec::new()).unwrap_or_default();
    laid.into_iter().filter(|one| !one.skip).map(|one| one.span.map(|at| at * far)).collect()
}

/// The widest gap between `laid`, the lengths of both sides together: EN 1993-1-8 4.3.2.2(3) takes the smaller of the
/// distances to the next length on the same side and on the opposite one.
fn widest_gap(mut laid: Vec<[f64; 2]>) -> f64 {
    laid.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let mut widest: f64 = 0.0;
    let mut end = laid.first().map_or(0.0, |first| first[1]);
    for [from, to] in laid {
        widest = widest.max(from - end);
        end = end.max(to);
    }
    widest
}

fn row(rule: &'static str, value: f64, limit: f64, source: &'static str, text: String) -> Finding {
    Finding { value: Some(value), limit: Some(limit), unit: "mm", source: Some(source), ..Finding::plain(rule, Grade::Notice, text) }
}

/// In tension at most the smallest of 16 t, 16 t1 and 200 mm, in compression or shear of 12 t, 12 t1, 0.25 b and 200 mm.
fn en_gap(gap: f64, thinner: Option<f64>) -> Option<Finding> {
    let most = |times: f64| thinner.map_or(200.0, |t| (times * t).min(200.0));
    let (tension, compression) = (most(16.0), most(12.0));
    if gap <= compression + READ {
        return None;
    }
    let by = match thinner {
        Some(t) => format!("16 and 12 times the thinner part, {t:.2} mm, and no more than 200.00 mm"),
        None => "the thickness of the parts could not be read, which can ask for less".to_owned(),
    };
    let text = format!(
        "The gaps between the intermittent lengths are up to {gap:.2} mm: at most {tension:.2} mm is asked in a built-up member in tension \
         ({EN_GAP}), {compression:.2} mm in one in compression or shear ({EN_GAP_PRESSED}): {by}. EN 1993-1-8:2024 6.3.2.3(4), Figure 6.2 asks for \
         less in compression or shear where the steel's yield strength fy is above 235 N/mm²: 12 times the thinner part times √(235/fy). In \
         compression or shear a quarter of the plate's width is a limit too, which is not checked. The load is not known here: a notice only, the \
         weld is not changed for it."
    );
    let (limit, source) = if gap > tension + READ { (tension, EN_GAP) } else { (compression, EN_GAP_PRESSED) };
    Some(row("intermittent_gap", gap, limit, source, text))
}

/// At most 24 times the thinner plate and 12 in [300 mm], whatever the load; members in compression have their own limit.
fn aws_gap(family: Family, gap: f64, thinner: Option<f64>) -> Option<Finding> {
    let most = family.aws_size(192.0, 300.0);
    let limit = thinner.map_or(most, |t| (24.0 * t).min(most));
    if gap <= limit + READ {
        return None;
    }
    let by = match thinner {
        Some(t) => format!("24 times the thinner plate, {t:.2} mm, and no more than {most:.2} mm"),
        None => "the thickness of the plates could not be read, which can ask for less".to_owned(),
    };
    let text = format!(
        "The gaps between the intermittent lengths are up to {gap:.2} mm: at most {limit:.2} mm is asked where they hold a plate of a built-up \
         member, whatever the load ({AWS_GAP}: {by}). A member in compression can ask for less (4.13.2.2), which is not checked. A notice \
         only, the weld is not changed for it."
    );
    Some(row("intermittent_gap", gap, limit, AWS_GAP, text))
}

/// A fillet with an effective length under 30 mm or 6 times its throat, whichever is larger, is not designed to carry load.
/// The throat is taken off for each end that is not full size (4.5.1(1): twice the throat for both).
fn en_length(side: &SideRow, laid: &[[f64; 2]]) -> Option<Finding> {
    let throat = side.throat?;
    let least = (6.0 * throat).max(30.0);
    let long = shortest(laid)? - f64::from(side.run_out) * throat;
    if long >= least - READ {
        return None;
    }
    let long = long.max(0.0);
    let text = format!(
        "The shortest length of the fillet is full size over {long:.2} mm: under {least:.2} mm it is not to be designed to carry load, of any \
         kind ({EN_LENGTH}: 30.00 mm, and 6 times the throat). A notice only, the weld is not changed for it."
    );
    Some(row("fillet_length", long, least, EN_LENGTH, text))
}

/// The segments of an intermittent fillet are at least 1-1/2 in [38 mm] long.
fn aws_length(family: Family, side: &SideRow, laid: &[[f64; 2]]) -> Option<Finding> {
    side.throat.filter(|_| side.intermittent)?;
    let least = family.aws_size(24.0, 38.0);
    let long = shortest(laid).filter(|long| *long < least - READ)?;
    let text = format!(
        "The shortest of the intermittent lengths is {long:.2} mm: at least {least:.2} mm is asked, whatever the load ({AWS_LENGTH}). A notice \
         only, the weld is not changed for it."
    );
    Some(row("fillet_length", long, least, AWS_LENGTH, text))
}

fn shortest(laid: &[[f64; 2]]) -> Option<f64> {
    laid.iter().map(|[from, to]| to - from).reduce(f64::min)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::weld::{WeldSection, WeldSpans};

    fn fillet(throat: f64, length_mm: f64, pitch_mm: f64) -> WeldSettings {
        WeldSettings {
            weld_type: "fillet".into(),
            symbol_standard: "iso2553_2019_a".into(),
            size: [("a".to_owned(), throat)].into(),
            spans: Some(WeldSpans { count: 3, length_mm, pitch_mm }),
            ends: "square".into(),
            ..WeldSettings::default()
        }
    }

    fn told(s: &WeldSettings, thinner: f64) -> Vec<(&'static str, f64, f64)> {
        let rows = of_lengths(s, Some(thinner));
        assert!(rows.iter().all(|r| r.grade == Grade::Notice), "a notice only: {rows:?}");
        rows.iter().map(|r| (r.rule, (r.value.unwrap() * 1e3).round() / 1e3, r.limit.unwrap())).collect()
    }

    /// Figure 4.1 on parts 8 mm thick: 16 t = 128 in tension, 12 t = 96 in compression or shear; on 16 mm parts 200 for both
    /// (12 t = 192 in compression). The gap is the pitch less the length: 60, 110, 160.
    #[test]
    fn the_gap_between_intermittent_lengths_is_judged_for_each_load_t253() {
        assert!(told(&fillet(4.0, 40.0, 100.0), 8.0).is_empty());
        assert_eq!(told(&fillet(4.0, 40.0, 150.0), 8.0), [("intermittent_gap", 110.0, 96.0)]);
        assert_eq!(told(&fillet(4.0, 40.0, 200.0), 8.0), [("intermittent_gap", 160.0, 128.0)]);
        assert_eq!(told(&fillet(4.0, 40.0, 250.0), 16.0), [("intermittent_gap", 210.0, 200.0)]);
        let said = &of_lengths(&fillet(4.0, 40.0, 150.0), Some(8.0))[0].text;
        assert!(
            said.contains("128.00 mm is asked in a built-up member in tension") && said.contains("96.00 mm in one in compression or shear"),
            "{said}"
        );
        // staggered, the next length on the other side starts half a pitch on: 100 - 40 = 60; opposite each other, 160
        let both = WeldSettings { both_sides: true, ..fillet(4.0, 40.0, 200.0) };
        assert!(told(&WeldSettings { staggered: true, ..both.clone() }, 8.0).is_empty());
        assert_eq!(told(&both, 8.0), [("intermittent_gap", 160.0, 128.0)]);
        // the middle one of three left out: 200 - 40
        let skipped = WeldSection { number: 2, skip: true, ..WeldSection::default() };
        assert_eq!(told(&WeldSettings { sections: vec![skipped], ..fillet(4.0, 40.0, 100.0) }, 8.0), [("intermittent_gap", 160.0, 128.0)]);
        // AWS D1.1: 24 t = 192, whatever the load
        let aws = |pitch| WeldSettings { symbol_standard: "aws_a2_4_2020".into(), ..fillet(4.0, 40.0, pitch) };
        assert!(told(&aws(230.0), 8.0).is_empty());
        assert_eq!(told(&aws(240.0), 8.0), [("intermittent_gap", 200.0, 192.0)]);
    }

    /// Three lengths of 40 at 80 end at 200: nothing bare on a joint of 200, 30 mm on one of 230. The first left out, 80 are
    /// bare at the start. Staggered by 40 on a joint of 240 the other side has the end. A ring has no ends, a From/To may have
    /// another weld beside it, and AWS D1.1 does not ask.
    #[test]
    fn a_length_is_asked_at_each_end_of_the_part_t332() {
        let on = |s: &WeldSettings, notices: &[WeldNotice]| of_ends(s, Some(8.0), notices).map(|row| (row.value.unwrap() * 1e3).round() / 1e3);
        let long = |length: f64| WeldNotice::PathLength { length };
        let own = fillet(4.0, 40.0, 80.0);
        assert_eq!(on(&own, &[long(200.0)]), None);
        assert_eq!(on(&own, &[long(230.0)]), Some(30.0));
        assert_eq!(on(&own, &[]), None, "no joint read");
        let skipped = WeldSection { number: 1, skip: true, ..WeldSection::default() };
        assert_eq!(on(&WeldSettings { sections: vec![skipped], ..own.clone() }, &[long(200.0)]), Some(80.0));
        let both = WeldSettings { both_sides: true, ..own.clone() };
        assert_eq!(on(&both, &[long(240.0), long(240.0)]), Some(40.0));
        assert_eq!(on(&WeldSettings { staggered: true, ..both }, &[long(240.0), long(240.0)]), None);
        assert_eq!(on(&own, &[long(230.0), WeldNotice::PathCloses]), None);
        assert_eq!(on(&WeldSettings { extent: Some([0.0, 210.0]), ..own.clone() }, &[long(230.0)]), None);
        assert_eq!(on(&WeldSettings { spans: None, ..own.clone() }, &[long(230.0)]), None, "welded whole");
        assert_eq!(on(&WeldSettings { symbol_standard: "aws_a2_4_2020".into(), ..own }, &[long(230.0)]), None);
    }

    /// On a joint of 300: 40, 40 and 40 from its two ends in is 40 at the ends; 80 and 80 is 80; staggered or short of an end 0.
    #[test]
    fn the_shortest_length_at_an_end_h65() {
        let ends = |laid: &[Vec<[f64; 2]>]| shortest_end(laid, 300.0);
        let (thirds, halves) = (vec![[0.0, 40.0], [130.0, 170.0], [260.0, 300.0]], vec![[0.0, 80.0], [220.0, 300.0]]);
        assert_eq!(ends(std::slice::from_ref(&thirds)), Some(40.0));
        assert_eq!(ends(std::slice::from_ref(&halves)), Some(80.0));
        assert_eq!(ends(&[halves.clone(), thirds]), Some(40.0));
        assert_eq!(ends(&[halves, vec![[0.0, 80.0], [200.0, 280.0]]]), Some(0.0));
        assert_eq!(ends(&[]), None);
    }

    /// The larger of 30 mm and 6 a: 30 at a 4, 36 at a 6. Tapered at both ends a length of 36 is full size over 36 - 2 x 4 = 28.
    /// AWS D1.1: 38 mm. Neither on aluminium, nor EN 1993-1-8 on sheets under 4 mm.
    #[test]
    fn a_length_too_short_to_carry_load_is_told_t253() {
        assert_eq!(told(&fillet(4.0, 20.0, 60.0), 8.0), [("fillet_length", 20.0, 30.0)]);
        assert!(told(&fillet(4.0, 32.0, 60.0), 8.0).is_empty());
        assert_eq!(told(&fillet(6.0, 32.0, 60.0), 8.0), [("fillet_length", 32.0, 36.0)]);
        assert_eq!(told(&WeldSettings { ends: "tapered".into(), ..fillet(4.0, 36.0, 60.0) }, 8.0), [("fillet_length", 28.0, 30.0)]);
        let from_to = WeldSettings { spans: None, extent: Some([10.0, 25.0]), ..fillet(4.0, 20.0, 60.0) };
        assert_eq!(told(&from_to, 8.0), [("fillet_length", 25.0, 30.0)]);
        assert!(told(&WeldSettings { spans: None, ..fillet(4.0, 20.0, 60.0) }, 8.0).is_empty(), "welded whole");
        assert_eq!(told(&WeldSettings { symbol_standard: "aws_a2_4_2020".into(), ..fillet(4.0, 32.0, 60.0) }, 8.0), [("fillet_length", 32.0, 38.0)]);
        assert!(told(&WeldSettings { quality: Some("ISO 10042-C".into()), ..fillet(4.0, 20.0, 60.0) }, 8.0).is_empty());
        assert!(told(&fillet(4.0, 20.0, 60.0), 3.0).is_empty());
    }

    /// W230: the limits of the lengths are cited from both editions of EN 1993-1-8, each with its clause. But for the 12 times of a gap in
    /// compression or shear: the 2024 edition asks for less in steel above 235 N/mm², which the words say.
    #[test]
    fn the_length_sources_name_both_editions_w230() {
        for (source, clauses) in [
            (EN_GAP, ["4.3.2.2(2)", "6.3.2.3(4), Figure 6.2"]),
            (EN_ENDS, ["4.3.2.2(4)", "6.3.2.3(2)"]),
            (EN_MEMBER, ["4.3.2.2(5)", "6.3.2.3(4), Figure 6.2"]),
            (EN_LENGTH, ["4.5.1(2)", "6.5.1(2)"]),
        ] {
            let named = ["EN 1993-1-8:2005 ", "EN 1993-1-8:2024 "]
                .iter()
                .zip(clauses)
                .all(|(edition, clause)| source.contains(&format!("{edition}{clause}")));
            assert!(named, "{source}");
        }
        // on parts of 8: a gap of 110 is over 12 t = 96 alone, one of 160 over 16 t = 128 as well
        for (pitch, limit, both) in [(150.0, 96.0, false), (200.0, 128.0, true)] {
            let gap = &of_lengths(&fillet(4.0, 40.0, pitch), Some(8.0))[0];
            let source = gap.source.unwrap();
            assert_eq!((gap.limit, source.contains(":2024")), (Some(limit), both), "{source}");
            assert!(gap.text.contains("12 times the thinner part times √(235/fy)") && gap.text.contains(source), "{}", gap.text);
        }
    }
}
