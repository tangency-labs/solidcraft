//! A weld symbol's place in the 3D view (T309, #18275, RFC 0025): what the weld record saves about
//! it ([`Placement`]) and where its weld's joint is now ([`weld_tie`]), for the display that draws
//! the symbol. The points themselves are worked out in
//! [`crate::symbol_place`].
//!
//! - [`Placement`] is what the user chose, saved on the weld record: where along the joint the
//!   arrow lands, and the elbow's offset from the arrow in the joint's own frame (along the run,
//!   toward the leader's side, across both), so the symbol turns and moves with the parts.
//! - [`Tie`] is where the joint is now, worked out from the weld's saved settings and the parts as
//!   they are placed, never saved. The symbol follows the record, never the view: the leader comes
//!   from the weld's own side (the open corner or the face the groove opens to) when the weld is on
//!   the arrow side or both sides, and from across the joint when the record puts it on the other
//!   side.
//!
//! Where the tie comes from:
//! - Fillet, butt, edge and tack welds on a joint picked as two faces: the joint found again
//!   between the two parts ([`joint_of`]), cut to the weld's stretch. A butt weld picked on its
//!   groove's walls (no joint's own faces): the seam between the plates on the arrow side, in the
//!   middle of the gap (`groove_seam`), one tie for the weld; no seam read, the saved point.
//!   None when the parts are farther apart than the weld bridges, or a part its picks name is
//!   gone.
//! - Seam welds: their path on the sheet they are picked on, its middle piece where it turns
//!   ([`seam_run`]), leader out of that sheet. A stake weld's path lies over its web's middle, not
//!   where the sheet was clicked.
//! - A weld over a contact area: its rim ([`rim_tie`]).
//! - Anything else (spot, plug, stud, surfacing, a joint picked another way): the point the
//!   weld's point pick saved (a spot's `point`, not the sheet its `area` pick names), else the
//!   first other pick's, leader from above.

use serde::{Deserialize, Serialize};
use solidcraft_kernel::{Body, Result};

use crate::symbol_place as place;
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_build::seam_run;
use crate::weld_joints::{DEFAULT_REACH_MM, FoundJoint, JointKind, find_joints, joint_group, joint_of};

/// The farthest an elbow may sit from its arrow, mm.
pub const MAX_OFFSET_MM: f64 = 1.0e6;

/// The side a symbol at a saved point leans toward: up.
const UP: [f64; 3] = [0.0, 0.0, 1.0];

/// The pick group whose saved point a weld without a joint is drawn at, before any other.
const POINT_GROUP: &str = "point";

/// Where a weld symbol's arrow lands and where its elbow sits, as the user left them. Both `None`:
/// the arrow at the joint's middle and the elbow at the display's default place.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Placement {
    /// The elbow's offset from the arrow, mm, in the joint's frame ([`Tie::frame`]): along the run,
    /// toward the leader's side, across both. None: the display's default place.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offset: Option<[f64; 3]>,
    /// Where the arrow lands, as a part of the joint's length from its start, `0..=1`. None: the
    /// middle.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub along: Option<f64>,
}

impl Placement {
    /// Nothing chosen: the default place.
    pub fn is_default(&self) -> bool {
        self.offset.is_none() && self.along.is_none()
    }

    /// Refuses an offset that is not finite or farther than [`MAX_OFFSET_MM`], and an `along`
    /// outside `0..=1`.
    pub fn validate(&self) -> std::result::Result<(), String> {
        if self.offset.is_some_and(|o| o.iter().any(|v| !v.is_finite()) || place::length(o) > MAX_OFFSET_MM) {
            return Err(format!("a symbol's offset must be finite and at most {MAX_OFFSET_MM} mm"));
        }
        if self.along.is_some_and(|t| !(0.0..=1.0).contains(&t)) {
            return Err("a symbol's `along` is a part of the joint's length, from 0 to 1".into());
        }
        Ok(())
    }
}

/// The smallest and largest lettering height a symbol's look takes, screen points.
pub const FONT_SIZES: std::ops::RangeInclusive<f64> = 4.0..=72.0;
/// The thinnest and thickest line a symbol's look takes, screen points.
pub const LINE_WIDTHS: std::ops::RangeInclusive<f64> = 0.1..=10.0;

/// The longest font name a look saves, bytes.
const FONT_NAME: usize = 200;

/// The lettering of a weld symbol in the 3D view: the view's proportional font, its monospace one,
/// or an installed font by its family name (the proportional one where that is not installed).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Font {
    Proportional,
    Monospace,
    Named(String),
}

/// How a weld symbol looks in the 3D view (W79), saved on the weld (`WeldSettings::symbol_look`)
/// and as the design's default (`Document::weld_symbol_look`). A part left unset takes the
/// design's default, then the view's own: the theme's text colour and body font, lines a tenth of
/// the lettering height (ISO 3098-2 lettering B, as ISO 2553:2019 4.1 asks).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Look {
    /// sRGB.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub colour: Option<[u8; 3]>,
    /// Every line's width (arrow line, reference line, symbol), screen points.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line_width: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font: Option<Font>,
    /// The lettering's height, screen points; the whole symbol scales with it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_size: Option<f64>,
}

impl Look {
    /// Nothing set: the default look.
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Refuses a font size outside [`FONT_SIZES`], a line width outside [`LINE_WIDTHS`] and a font
    /// name that is empty, too long or has control characters.
    pub fn validate(&self) -> std::result::Result<(), String> {
        if self.font_size.is_some_and(|h| !FONT_SIZES.contains(&h)) {
            return Err(format!("a symbol's font size is {} to {} points", FONT_SIZES.start(), FONT_SIZES.end()));
        }
        if self.line_width.is_some_and(|d| !LINE_WIDTHS.contains(&d)) {
            return Err(format!("a symbol's line width is {} to {} points", LINE_WIDTHS.start(), LINE_WIDTHS.end()));
        }
        if let Some(Font::Named(name)) = &self.font
            && (name.trim().is_empty() || name.len() > FONT_NAME || name.chars().any(char::is_control))
        {
            return Err(format!("a symbol's font is an installed font's name, at most {FONT_NAME} bytes"));
        }
        Ok(())
    }

    /// This look, each part it leaves unset taken from `under`.
    pub fn or(self, under: Self) -> Self {
        Self {
            colour: self.colour.or(under.colour),
            line_width: self.line_width.or(under.line_width),
            font: self.font.or(under.font),
            font_size: self.font_size.or(under.font_size),
        }
    }
}

/// The design's default look as a file gives it; one that is out of range is dropped (the view's
/// own look shows), never refused.
pub fn checked_look<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Option<Look>, D::Error> {
    Ok(Option::<Look>::deserialize(d)?.filter(|look| look.validate().is_ok() && !look.is_default()))
}

/// Where a weld's joint is now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tie {
    /// The joint's start and end, mm in the design's frame; the same point twice for a point.
    pub run: [[f64; 3]; 2],
    /// Unit direction off the joint toward the side the leader comes from.
    pub side: [f64; 3],
    /// Unit direction across the joint toward the member prepared alone, which the arrow line
    /// breaks to point at (ISO 2553:2019 4.6.3); None: a straight arrow line.
    pub prepared: Option<[f64; 3]>,
}

/// A tie with a placement applied: where the display draws the arrow and the elbow.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Resolved {
    /// Where the arrow touches the model.
    pub arrow: [f64; 3],
    /// Where the elbow sits; None: the display's default place, beside the arrow toward `side`.
    pub elbow: Option<[f64; 3]>,
    /// As [`Tie::side`].
    pub side: [f64; 3],
    /// As [`Tie::prepared`].
    pub prepared: Option<[f64; 3]>,
}

impl Tie {
    /// A tie, or None when the run's ends, the step between them or the side are not finite, or
    /// the side has no length.
    pub fn new(run: [[f64; 3]; 2], side: [f64; 3]) -> Option<Self> {
        let side = place::unit_side(side)?;
        place::finite_run(run).then_some(Self { run, side, prepared: None })
    }

    /// The joint's frame: along the run, toward the side, across both (right-handed, unit).
    pub fn frame(&self) -> [[f64; 3]; 3] {
        place::frame(self.run, self.side)
    }

    /// The point `t` (0..=1, clamped) along the run; 0 and 1 are its ends exactly.
    pub fn at(&self, t: f64) -> [f64; 3] {
        place::at(self.run, t)
    }

    /// The arrow and elbow `placement` puts on this tie.
    pub fn resolve(&self, placement: &Placement) -> Resolved {
        let arrow = self.at(placement.along.unwrap_or(0.5));
        let elbow = placement.offset.map(|o| place::elbow(self.run, self.side, arrow, o));
        Resolved { arrow, elbow, side: self.side, prepared: self.prepared }
    }
}

/// The piece of `path` that half its length lies on; None for a path of one point.
fn middle_piece(path: &[[f64; 3]]) -> Option<[[f64; 3]; 2]> {
    let pieces = || path.windows(2).filter_map(|w| <[[f64; 3]; 2]>::try_from(w).ok());
    let long = |[a, b]: [[f64; 3]; 2]| place::length([0, 1, 2].map(|k| b[k] - a[k]));
    let mut left = pieces().map(long).sum::<f64>() / 2.0;
    pieces().find(|piece| {
        left -= long(*piece);
        left <= 0.0
    })
}

/// [`weld_tie`] without the prepared member.
fn joint_tie(settings: &WeldSettings, parts: &[(&str, &Body)]) -> Result<Option<Tie>> {
    // partial penetration in a corner's cutout lies on the side clicked: the arrow points from there (w611)
    if let Some((at, way)) = crate::weld_build::clicked_from(settings, parts) {
        return Ok(Tie::new([at, at], way));
    }
    // a round side picked for its foot: the arrow at the foot, not up where the side was clicked (W372)
    if let Some(by_edges) = crate::weld_build::as_edges(settings, parts) {
        return joint_tie(&by_edges, parts);
    }
    let saved = || {
        let point = settings.picks.get(POINT_GROUP).into_iter().flatten().find_map(saved_point);
        let other = || settings.picks.iter().filter(|(group, _)| group.as_str() != POINT_GROUP).flat_map(|(_, p)| p).find_map(saved_point);
        point.or_else(other).and_then(|p| Tie::new([p, p], UP))
    };
    if settings.weld_type == "seam"
        && let Some((path, up)) = seam_run(settings, parts)
        && let Some(run) = middle_piece(&path)
    {
        return Ok(Tie::new(run, up));
    }
    // a plug or slot weld: the hole it fills, not the plate where it was clicked
    if let Some((at, up)) = crate::weld_build::plug_mouth(settings, parts) {
        return Ok(Tie::new([at, at], up));
    }
    let Some((group, _)) = joint_group(&settings.weld_type) else {
        return Ok(saved());
    };
    let part = |pick: &WeldPick| pick.body.as_deref().and_then(|name| parts.iter().find(|(n, _)| *n == name).map(|(_, body)| *body));
    let (pa, pb, from, to) = match settings.picks.get(group).map_or(&[][..], Vec::as_slice) {
        [a, b] if a.face.is_some() && b.face.is_some() => {
            let (Some(pa), Some(pb)) = (part(a), part(b)) else {
                return Ok(None);
            };
            (pa, pb, a.face, b.face)
        }
        // a groove picked on one plate's face (one click): the other plate as its builder takes
        // it, the point of it nearest the click standing for its pick
        [a] if settings.weld_type == "butt" && a.face.is_some() => {
            let Some(pa) = part(a) else {
                return Ok(None);
            };
            // (a pick its builder cannot read: the saved point, as for no plate found)
            let other =
                crate::weld_build::groove_other_plate(settings, parts).ok().flatten().and_then(|(i, to)| parts.get(i).map(|&(_, pb)| (pb, to)));
            let Some((pb, to)) = other else {
                return Ok(saved());
            };
            (pa, pb, a.face, Some(to))
        }
        _ => return Ok(saved()),
    };
    // the usual reach first, then as far as the weld bridges (a V on a strip: 22 mm), as the weld
    // tool looks: searched that far at once, a thin plate's far edges read as joints too
    let wide = crate::weld_joints::max_gap(settings, None).map_or(DEFAULT_REACH_MM, |g| g.mm.max(DEFAULT_REACH_MM));
    let mut joint = joint_of(settings, [pa, pb], DEFAULT_REACH_MM)?;
    if joint.is_none() && wide > DEFAULT_REACH_MM {
        joint = joint_of(settings, [pa, pb], wide)?;
    }
    let joint = match joint {
        Some(joint) => joint,
        // parts farther apart than the weld bridges, as its builder reads them
        None if crate::weld_build::within_gap(settings, [pa, pb], "a weld").is_err() => return Ok(None),
        // picks that are not the joint's own two faces (a groove picked on its walls, as the weld
        // tool takes them, F10): the seam between the plates, in the middle of the gap; else the
        // saved point, as one face picked
        None => {
            let mut seam = groove_seam(settings, [pa, pb], DEFAULT_REACH_MM)?;
            if seam.is_none() && wide > DEFAULT_REACH_MM {
                seam = groove_seam(settings, [pa, pb], wide)?;
            }
            match (seam, from, to) {
                (Some(seam), Some(from), Some(to)) => mid_gap(seam, from, to),
                _ => return Ok(saved()),
            }
        }
    };
    let across = settings.side == "other" && !settings.both_sides;
    let side = if across { joint.air.map(|v| -v) } else { joint.air };
    Ok(Tie::new(joint.path, side))
}

/// Lengths and gaps this close count as the same, mm (as the builder tells a square gap's sides).
const SAME_MM: f64 = 0.1;

/// The seam a butt weld picked on its groove's walls runs along (F10): of the straight flush
/// joints between `parts` within `reach`, the longest (the groove's length, not a plate's end
/// across its thickness), then the widest open (a V opens widest on its arrow side), then the
/// upper by Z, X, Y (a square gap's arrow side, as the builder reads it). None for another weld,
/// one that saved which of several runs it is on (`contact`: never moved onto another), no
/// such joint, and a T, whose parts have a longer corner between them: they are flush at its ends only.
/// shortcut: one groove between the two parts; take the seam nearest the picks if two plates
/// with two grooves between them show the symbol on the wrong one.
fn groove_seam(settings: &WeldSettings, parts: [&Body; 2], reach: f64) -> Result<Option<FoundJoint>> {
    if settings.weld_type != "butt" || settings.contact.is_some() {
        return Ok(None);
    }
    let runs: Vec<FoundJoint> = find_joints(parts, reach)?.into_iter().filter(|j| j.arc.is_none() && j.kind == JointKind::Flush).collect();
    let length = |j: &FoundJoint| place::length([0, 1, 2].map(|k| j.path[1][k] - j.path[0][k]));
    let open = |j: &FoundJoint| (j.gap[0] + j.gap[1]) / 2.0;
    let longest = runs.iter().map(length).fold(0.0, f64::max);
    let long = |j: &FoundJoint| length(j) >= longest - SAME_MM;
    let widest = runs.iter().filter(|&j| long(j)).map(open).fold(f64::NEG_INFINITY, f64::max);
    let up = |j: &FoundJoint| [2, 0, 1].map(|k| j.air[k]);
    Ok(runs.into_iter().filter(|j| long(j) && open(j) >= widest - SAME_MM).max_by(|x, y| {
        let (u, v) = (up(x), up(y));
        (0..3).find(|&k| (u[k] - v[k]).abs() > SAME_MM).map_or(std::cmp::Ordering::Equal, |k| u[k].total_cmp(&v[k]))
    }))
}

/// Flush `joint`'s path moved from part 0's edge across to the middle of the gap at each end,
/// toward `to` (the other wall's pick) from `from` (the first's). As found where no side tells.
fn mid_gap(mut joint: FoundJoint, from: [f64; 3], to: [f64; 3]) -> FoundJoint {
    let [a, b] = joint.path;
    let (d, n) = ([0, 1, 2].map(|k| b[k] - a[k]), joint.air);
    let c = [d[1] * n[2] - d[2] * n[1], d[2] * n[0] - d[0] * n[2], d[0] * n[1] - d[1] * n[0]];
    let (l, toward) = (place::length(c), (0..3).map(|k| (to[k] - from[k]) * c[k]).sum::<f64>());
    if !(l.is_finite() && l > 1e-9 && toward.is_finite() && toward.abs() > 1e-9) || joint.gap.iter().any(|g| !g.is_finite()) {
        return joint;
    }
    let s = toward.signum() / l;
    for (end, gap) in joint.path.iter_mut().zip(joint.gap) {
        *end = std::array::from_fn(|k| end[k] + c[k] * s * gap / 2.0);
    }
    joint
}

/// Where the joint of a weld with `settings` is now, `parts` the model's parts as placed now (as
/// for [`crate::weld_build::build_weld`]: a groove picked on one plate finds the other among
/// them). A groove picked on its walls is tied to the seam between its plates, mid-gap, so its
/// arrow slides along the weld like any other; at its saved point only where no seam is read.
/// None when its parts are farther apart than the weld bridges, a part its picks name is gone,
/// or the weld saved no point at all.
///
/// # Errors
/// The kernel's failure reading a face or an edge while finding the joint.
pub fn weld_tie(settings: &WeldSettings, parts: &[(&str, &Body)]) -> Result<Option<Tie>> {
    // (a face split since it was picked is the one it was)
    if let Some(tie) = crate::weld_build::asked_whole(settings, parts, weld_tie) {
        return tie;
    }
    let Some(mut tie) = joint_tie(settings, parts)? else {
        return Ok(None);
    };
    tie.prepared = prepared_toward(settings, parts, &tie);
    Ok(Some(tie))
}

/// The unit direction across the joint toward a member prepared alone, which the arrow line breaks
/// to point at (ISO 2553:2019 4.6.3); None for any other weld, or no side to tell.
fn prepared_toward(settings: &WeldSettings, parts: &[(&str, &Body)], tie: &Tie) -> Option<[f64; 3]> {
    let [cut, other] = crate::weld_build::prepared_part_of(settings, parts)?;
    let middle = |i: usize| {
        let b = parts.get(i)?.1.exact_bounds().ok()?;
        Some(<[f64; 3]>::from((b.min + b.max) / 2.0))
    };
    let to = middle(cut)?;
    let across = if tie.run[0] == tie.run[1] {
        // shortcut: a weld tied at its saved point (one face picked) has no run here, so across
        // is from the other plate's middle to the cut one's, square to the side: exact for plates
        // side by side as long; upgrade to the groove's own run if a short plate beside a long
        // one shows the break askew
        let from = middle(other)?;
        let d: [f64; 3] = std::array::from_fn(|k| to[k] - from[k]);
        let up: f64 = (0..3).map(|k| d[k] * tie.side[k]).sum();
        let flat: [f64; 3] = std::array::from_fn(|k| d[k] - up * tie.side[k]);
        let length = place::length(flat);
        // plates stacked along the side say no side
        (length.is_finite() && length > 1e-6).then(|| flat.map(|v| v / length))?
    } else {
        // across the joint's own frame, toward the side the cut plate's middle lies on
        let [_, _, across] = tie.frame();
        let at = tie.at(0.5);
        let reach: f64 = (0..3).map(|k| (to[k] - at[k]) * across[k]).sum();
        // a plate whose middle lies on the joint's own plane says no side
        (reach.is_finite() && reach.abs() > 1e-6).then(|| across.map(|v| v * reach.signum()))?
    };
    Some(across)
}

/// Where a floating weld (T79) is drawn: on the first piece of its sketch `path`, a line's run (a
/// curve's start, as a point), the leader from the side of the sketch its weld stands on (the
/// sketch's normal; the other way with `flip_up`). None for an empty path.
pub fn float_tie(settings: &WeldSettings, path: &crate::weld_float::FloatPath) -> Option<Tie> {
    let [a, b] = match path.paths.first()?.first()? {
        solidcraft_kernel::PathSeg::Line { a, b } => [*a, *b],
        curved => [curved.start(); 2],
    };
    let run = [[a.x, a.y, a.z], [b.x, b.y, b.z]];
    let lift = if settings.flip_up { -1.0 } else { 1.0 };
    let up = crate::weld_float::start_up(path.paths.first()?, path.up).unwrap_or(path.up);
    Tie::new(run, up.map(|v| v * lift))
}

/// Where each spot of a spot weld is, in pick order: a tie at each saved point, leader from
/// above, for a symbol per spot. Empty for another weld type. The spots are the ones built: the
/// fixed points picked, else the clicks on the first part clicked; a click on another sheet names
/// that sheet and is no spot.
pub fn spot_ties(settings: &WeldSettings) -> Vec<Tie> {
    spot_picks(settings).into_iter().filter_map(saved_point).filter_map(|p| Tie::new([p, p], UP)).collect()
}

/// The picks of a spot weld that are its spots ([`spot_ties`]), in the order they are laid.
pub(crate) fn spot_picks(settings: &WeldSettings) -> Vec<&WeldPick> {
    if settings.weld_type != "spot" {
        return Vec::new();
    }
    let picks = settings.picks.get(POINT_GROUP).map_or(&[][..], Vec::as_slice);
    let fixed = picks.iter().any(|p| p.point.is_some());
    let top = picks.first().and_then(|p| p.body.as_deref());
    picks.iter().filter(|p| if fixed { p.point.is_some() } else { p.body.as_deref() == top }).collect()
}

/// The point a pick saved: a fixed point, or where an edge or face was picked.
fn saved_point(pick: &WeldPick) -> Option<[f64; 3]> {
    pick.point.or(pick.edge).or(pick.face).filter(|p| p.iter().all(|v| v.is_finite()))
}

#[cfg(test)]
#[path = "weld_symbol_place_tests.rs"]
mod tests;
