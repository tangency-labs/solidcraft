//! The weld tolerance on lapped sheets (#24180 W30): what of the fit-up under a spot, a seam or a
//! projection weld counts as perfect, what is told, and how far apart no fusion weld is left. The
//! values are [`crate::weld_tolerance`]'s, or the user's own; the bodies are built on the faces as
//! they are whatever these say.

use solidcraft_kernel::Body;

use super::{GAP_SLACK, Result, WeldBuildRefusal, WeldNotice, fit_up, fusion_depth, level};
use crate::weld::WeldSettings;
use crate::weld_spot::{SpotNotice, SpotSheet};
use crate::weld_stake::StakeTolerances;
use crate::weld_tolerance::{Deviation, Joint, Sizes};

/// Whether the weld tolerance of `s` for a `joint` of sheets `t` thick (a fusion weld's top one, else
/// the thinnest) counts `notice` as perfect.
pub(super) fn within(s: &WeldSettings, joint: Joint, t: f64, notice: SpotNotice) -> bool {
    let (deviation, off) = match notice {
        SpotNotice::Gap { gap, .. } => (Deviation::Gap, gap),
        SpotNotice::Overlap { overlap, .. } => (Deviation::Overlap, overlap),
        SpotNotice::Tilted { angle, .. } => (Deviation::Tilt, angle.to_degrees()),
    };
    s.tolerance(joint, deviation, Sizes { t, ..Sizes::default() }, level(s)).is_some_and(|band| off <= band.silent + GAP_SLACK)
}

/// What a resistance weld is told of `off`, what was off in its stack (under which projection), past
/// its weld tolerance: sheets by their place in `order`. No gap is too wide for a seam or a projection weld: ISO 14373
/// asks for contact and gives no number, so it is built and told (W30). A spot's: [`spot_apart`].
pub(super) fn pressed(
    s: &WeldSettings,
    off: impl Iterator<Item = (Option<usize>, SpotNotice)>,
    order: &[usize],
    parts: &[(&str, &Body)],
) -> Vec<WeldNotice> {
    // (the resistance band is no share of the sheets' thickness)
    off.filter(|x| !within(s, Joint::Resistance, 0.0, x.1)).map(|(projection, n)| fit_up(n, projection, order, parts)).collect()
}

/// How far apart the sheets under a resistance spot may stand (mm): a shop rule, from the sheet metal design guide on
/// hlhsheetmetal.com. No standard gives one: not AWS C1.1:2012, AWS D8.1M:2021 or ISO 14373 (AlexanderMech, 27 Dec 2026).
const SPOT_GAP: f64 = 0.2;

/// Refuses a resistance spot of `s` on sheets farther apart than [`SPOT_GAP`], by what was `off` in its stack. One of an
/// older design is laid across it, as it was ([`WeldSettings::spots_apart`]), and told.
pub(super) fn spot_apart(s: &WeldSettings, off: &[SpotNotice]) -> Result<Option<WeldNotice>> {
    let gaps = off.iter().filter_map(|n| if let SpotNotice::Gap { gap, .. } = *n { Some(gap) } else { None });
    let gap = gaps.fold(0.0, f64::max);
    if gap > SPOT_GAP + GAP_SLACK {
        if s.spots_apart {
            return Ok(Some(WeldNotice::SpotKeptApart { gap, max: SPOT_GAP }));
        }
        let (what, standard) = ("a spot weld", "a shop rule: no standard gives a gap");
        return Err(WeldBuildRefusal::TooFarApart { gap, max: SPOT_GAP, what, standard });
    }
    Ok(None)
}

/// What a fusion weld melts through on `stack`, and what it is told: the sheets it joins, all of a stack
/// picked, the first two of one found under a click (what lies under those may be the table the work lies
/// on, and the weld would melt half through it), named where it leaves one out. A gap between two of
/// them, as read at the weld's start (`gaps`) or at its widest along a seam (`off`), is melted through as
/// a sheet is, so the weld goes as deep into the last one as on touching sheets; a sheet pressed into the
/// one before it counts from that one's face.
///
/// # Errors
/// [`WeldBuildRefusal::TooFarApart`] across a gap as wide as the weld goes into the last sheet, or wider.
pub(super) fn fused(
    s: &WeldSettings,
    stack: &[SpotSheet],
    (gaps, off): (&[f64], &[SpotNotice]),
    picked_below: bool,
    order: &[usize],
    parts: &[(&str, &Body)],
) -> Result<(Vec<f64>, Vec<WeldNotice>)> {
    let (joined, rest) = stack.split_at(if picked_below { stack.len() } else { stack.len().min(2) });
    let place = |sheet: usize| joined.iter().position(|x| x.sheet == sheet);
    let off: Vec<SpotNotice> = off
        .iter()
        .copied()
        .filter(|n| match *n {
            SpotNotice::Gap { sheet, .. } | SpotNotice::Overlap { sheet, .. } | SpotNotice::Tilted { sheet, .. } => place(sheet).is_some(),
        })
        .collect();
    let top = joined.first().map_or(0.0, |x| x.thickness);
    let deep = joined.last().map_or(0.0, |x| fusion_depth(s) * x.thickness);
    let sizes = Sizes { t: top, reach: Some(deep), ..Sizes::default() };
    let widest = off.iter().filter_map(|n| if let SpotNotice::Gap { gap, .. } = *n { Some(gap) } else { None }).fold(0.0, f64::max);
    if let Some(max) = s.tolerance(Joint::Fusion, Deviation::Gap, sizes, level(s)).and_then(|band| band.refused_past)
        && widest > max + GAP_SLACK
    {
        let (what, standard) = ("a fusion weld", "wider, it would end before the lower sheet");
        return Err(WeldBuildRefusal::TooFarApart { gap: widest, max, what, standard });
    }

    let mut thicknesses = Vec::new();
    for (i, x) in joined.iter().enumerate() {
        let start = i.checked_sub(1).and_then(|before| gaps.get(before)).copied().unwrap_or(0.0);
        let widest = off.iter().filter_map(|n| match *n {
            SpotNotice::Gap { sheet, gap } if i > 0 && place(sheet) == Some(i) => Some(gap),
            _ => None,
        });
        let gap = widest.fold(start, f64::max);
        if gap > GAP_SLACK {
            thicknesses.push(gap);
        }
        let own = if gap < -GAP_SLACK { x.thickness + gap } else { x.thickness };
        // (a sheet all inside the one before it adds nothing to melt)
        if own > GAP_SLACK {
            thicknesses.push(own);
        }
    }
    let told = off.iter().filter(|n| !within(s, Joint::Fusion, top, **n)).map(|&n| fit_up(n, None, order, parts));
    let left = rest.first().and_then(|x| parts.get(*order.get(x.sheet)?)).map(|(name, _)| WeldNotice::SheetNotWelded { part: (*name).to_string() });
    let told = told.chain(left).collect();
    Ok((thicknesses, told))
}

/// What a plug weld is told where a part under it is tilted `degrees`, past its weld tolerance.
pub(super) fn plug_tilt(s: &WeldSettings, degrees: f64) -> Option<String> {
    let band = s.tolerance(Joint::Plug, Deviation::Tilt, Sizes::default(), level(s))?;
    (degrees > band.silent + GAP_SLACK).then(|| {
        let limit = if band.user { "the tolerance set for this weld" } else { band.source };
        format!(
            "The part below this plug is tilted {degrees:.2}\u{b0} under it, more than {limit}, {:.2}\u{b0}: the hole is filled to its own rim.",
            band.silent
        )
    })
}

/// The weld tolerances of a stake weld `s`: the stake's rows, or the user's own. None below the weld
/// tools' accuracy, which no model is truer than.
pub(super) fn stake(s: &WeldSettings) -> StakeTolerances {
    let own = StakeTolerances::DEFAULT;
    let silent = |deviation: Deviation, own: f64| {
        s.tolerance(Joint::Stake, deviation, Sizes::default(), level(s)).map_or(own, |band| band.silent).max(GAP_SLACK)
    };
    StakeTolerances {
        offset: silent(Deviation::Misalignment, own.offset),
        overlap: silent(Deviation::Overlap, own.overlap),
        drift: silent(Deviation::Drift, own.drift),
        // (a share of the skin's thickness, which the stake's site reads, unless the user gives mm)
        gap: s.tolerances.get(Deviation::Gap.key()).map(|gap| gap.max(GAP_SLACK)),
        ..own
    }
}
