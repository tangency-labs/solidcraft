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
//!   from the arrow side (the open corner picked, or the face the groove opens to), whichever side the
//!   weld is on: the arrow side is the one the arrow points to (ISO 2553:2019 4.7.2.1), so a leader from
//!   across the joint made a weld on the other side one on the side picked (W625).
//!
//! Where the tie comes from:
//! - Fillet, butt, edge and tack welds on a joint picked as two faces: the joint found again
//!   between the two parts ([`crate::weld_joints::joint_of`]), cut to the weld's stretch. A butt weld picked on its
//!   groove's walls (no joint's own faces): the seam between the plates on the arrow side, in the
//!   middle of the gap (`groove_seam`), one tie for the weld; picked on an edge of its seam, the
//!   seam along that edge. No seam read: a T's corner at the root, else the groove's own straight
//!   edge along the other plate, and the saved point where it has none (W110).
//!   None when the parts are farther apart than the weld bridges, or a part its picks name is
//!   gone.
//! - Fillet, edge and tack welds picked another way (an edge, one face): the straight joint their
//!   builder finds from the picks (`picked_tie`, W110), else the straight edge picked along the other
//!   part.
//! - A joint an opening cuts (a slot, a notch) is one run over all the stretches welded, and the arrow
//!   lands by default on a bead: never over the opening, nor between two lengths or tacks (W555,
//!   [`Tie::on_beads`]).
//! - A joint that turns (round a bar or a bend, over several joints picked that meet): the tie is on its
//!   first straight run, or a point of it, and the arrow slides along all of it ([`weld_course`], W625).
//! - A fillet or tacks on two faces with no straight joint (a bar on its plate): the edge they share,
//!   along it or, where it is curved, at its place nearest the click (`corner_run`).
//! - Seam welds: their path on the sheet they are picked on, its middle piece where it turns
//!   ([`seam_run`]), leader out of that sheet. A stake weld's path lies over its web's middle, not
//!   where the sheet was clicked.
//! - A weld over a contact area: its rim ([`rim_tie`]).
//! - Anything else (spot, plug, stud, surfacing, a joint picked another way): the point the
//!   weld's point pick saved (a spot's `point`, not the sheet its `area` pick names), else the
//!   first other pick's, leader from above.

use serde::{Deserialize, Serialize};
use solidcraft_kernel::{Body, Result, affine};

use crate::symbol_place as place;
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_build::{WeldNotice, seam_run};
use crate::weld_fillet::openings;
use crate::weld_joints::{DEFAULT_REACH_MM, FoundJoint, JointKind, find_joints, joint_group};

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
    /// toward the leader's side, across both; from the run's middle while `along` is None, so the symbol
    /// stays where it was put when its beads change (W555). None: the display's default place.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offset: Option<[f64; 3]>,
    /// Where the arrow lands, as a part of the joint's length from its start, `0..=1`. None: the
    /// middle, or the bead nearest it ([`Tie::rest`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub along: Option<f64>,
    /// The weld whose symbol its arrow starts from, for one symbol with several arrows (identical welds only: ISO
    /// 2553:2019 4.6.2; AWS A2.4:2012 6.6); its own id: one symbol with an arrow to each of its spots. None, or that
    /// weld gone or no longer the same: its own symbol.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub with: Option<u64>,
}

impl Placement {
    /// Nothing chosen: the default place.
    pub fn is_default(&self) -> bool {
        self.offset.is_none() && self.along.is_none() && self.with.is_none()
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
    /// The tail's items below one another, a line each (W550); unset or false: on one line.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tail_lines: Option<bool>,
    /// The arrow line drawn with a bend, where its weld lets it ([`Look`]'s reader decides: a groove's bend points at
    /// the member prepared alone, ISO 2553:2019 4.6.3 and AWS A2.4:2012 6.4.1); unset or false: straight.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jogged: Option<bool>,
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
            tail_lines: self.tail_lines.or(under.tail_lines),
            jogged: self.jogged.or(under.jogged),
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
    /// Where along the run, `0..=1`, the arrow lands until the user slides it: the middle, or where no
    /// bead lies there the middle of the one nearest it (W555).
    pub rest: f64,
}

/// A tie with a placement applied: where the display draws the arrow and the elbow.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Resolved {
    /// Where the arrow touches the model.
    pub arrow: [f64; 3],
    /// How far along the run (mm) the arrow is past the place the elbow's offset is measured from: 0 but
    /// where the arrow lies on a bead off the run's middle by itself ([`Tie::rest`]).
    pub ahead: f64,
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
        place::finite_run(run).then_some(Self { run, side, prepared: None, rest: 0.5 })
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
        let arrow = self.at(placement.along.unwrap_or(self.rest));
        // (not from an arrow the user did not slide: it goes to another bead when they change)
        let from = self.at(placement.along.unwrap_or(0.5));
        let elbow = placement.offset.map(|o| place::elbow(self.run, self.side, from, o));
        let long = place::length([0, 1, 2].map(|k| self.run[1][k] - self.run[0][k]));
        let ahead = if placement.along.is_none() { (self.rest - 0.5) * long } else { 0.0 };
        Resolved { arrow, ahead, elbow, side: self.side, prepared: self.prepared }
    }

    /// [`Self::resolve`], an arrow the user slid lying on the `course` its joint has where it turns ([`weld_course`]).
    /// The elbow's offset stays in this tie's one frame, so the symbol does not turn as its arrow goes round.
    pub fn resolve_on(&self, placement: &Placement, course: Option<&crate::weld_build::SymbolCourse>) -> Resolved {
        let at = self.resolve(placement);
        let Some((course, t)) = course.zip(placement.along) else { return at };
        let arrow = course.at(t);
        Resolved { arrow, elbow: placement.offset.map(|o| place::elbow(self.run, self.side, arrow, o)), ..at }
    }

    /// This tie with its arrow by default on one of the beads its builder `told` of (W555): the lengths and tacks
    /// laid, which may be counted along a path of several runs, and a From/To on a path that turns. As it is where
    /// it lies on one already, and where none is told along its run.
    pub fn on_beads(self, settings: &WeldSettings, told: &[WeldNotice]) -> Self {
        let mut beads: Vec<[[f64; 3]; 2]> = Vec::new();
        // (between limits, where they lie now)
        let extent = crate::weld_build::laid_extent(settings, told);
        for notice in told {
            match (notice, extent) {
                (WeldNotice::Sections { sections, .. }, _) => beads.extend(sections.iter().filter(|s| !s.skip).map(|s| s.ends)),
                (WeldNotice::PathCourse { points }, Some([from, long])) if settings.spans.is_none() => {
                    beads.extend(points.windows(2).filter_map(|w| {
                        let [(s, p), (e, q)] = *w else { return None };
                        let [lo, hi] = [from.max(s), (from + long).min(e)].map(|at| (at - s) / (e - s));
                        (lo < hi).then(|| [lo, hi].map(|t| openings::between([p, q], t)))
                    }));
                }
                _ => {}
            }
        }
        let [a, b] = self.run;
        let far = |p: [f64; 3], q: [f64; 3]| place::length([0, 1, 2].map(|k| q[k] - p[k]));
        let way: [f64; 3] = std::array::from_fn(|k| b[k] - a[k]);
        let (long, whole) = (far(a, b), affine::distance_along(a, way, b));
        // those that run along it, as fractions of it, each with how far beside it (the other side's
        // lie a plate's thickness off)
        let mut along: Vec<(f64, [f64; 2])> = Vec::new();
        for [p, q] in beads {
            let [s, e] = [p, q].map(|p| affine::distance_along(a, way, p) / whole);
            let [lo, hi] = [s.min(e).max(0.0), s.max(e).min(1.0)];
            if ((e - s).abs() * long - far(p, q)).abs() <= SAME_MM && lo < hi {
                along.push((far(p, openings::between(self.run, s)), [lo, hi]));
            }
        }
        let nearest = along.iter().map(|(off, _)| *off).fold(f64::INFINITY, f64::min);
        let beads: Vec<[f64; 2]> = along.into_iter().filter(|(off, _)| *off <= nearest + SAME_MM).map(|(_, bead)| bead).collect();
        if beads.iter().any(|[lo, hi]| (*lo..=*hi).contains(&self.rest)) {
            return self;
        }
        Self { rest: rest_on(&beads).unwrap_or(self.rest), ..self }
    }
}

/// The middle of a run where one of `beads` (its start and end, fractions of the run) lies over it, else the middle
/// of the bead nearest there. None for no bead.
fn rest_on(beads: &[[f64; 2]]) -> Option<f64> {
    if beads.iter().any(|[lo, hi]| *lo < 0.5 && 0.5 < *hi) {
        return Some(0.5);
    }
    let off = |t: &f64| (t - 0.5).abs();
    beads.iter().map(|[lo, hi]| (lo + hi) / 2.0).min_by(|x, y| off(x).total_cmp(&off(y)))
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
        // (a weld-on part's: at its foot, not the place on the plate beside it, which `area` saves)
        let group = if settings.on_part.is_some() { "ring" } else { POINT_GROUP };
        let point = settings.picks.get(group).into_iter().flatten().find_map(saved_point);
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
    if let Some(two) = crate::weld_build::parts_in_contact(settings, parts) {
        return Ok(rim_tie(settings, two)?.or_else(saved));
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
                crate::weld_build::other_plate(settings, group, parts).ok().flatten().and_then(|(i, to)| parts.get(i).map(|&(_, pb)| (pb, to)));
            let Some((pb, to)) = other else {
                return Ok(saved());
            };
            (pa, pb, a.face, Some(to))
        }
        _ => return Ok(picked_tie(settings, parts, group)?.or_else(|| corner_tie(settings, parts)).or_else(saved)),
    };
    // the usual reach first, then as far as the weld bridges (a V on a strip: 22 mm), as the weld
    // tool looks: searched that far at once, a thin plate's far edges read as joints too
    let joint = crate::weld_build::between_faces(settings, parts, [pa, pb], DEFAULT_REACH_MM)?;
    if !joint.is_empty() {
        return Ok(tie_over(settings, parts, &joint, None));
    }
    let wide = crate::weld_build::joint_reach(settings, [pa, pb]);
    if wide > DEFAULT_REACH_MM {
        let joint = crate::weld_build::between_faces(settings, parts, [pa, pb], wide)?;
        if !joint.is_empty() {
            return Ok(tie_over(settings, parts, &joint, None));
        }
    }
    // parts farther apart than the weld bridges, as its builder reads them
    if crate::weld_build::within_gap(settings, [pa, pb], "a weld").is_err() {
        return Ok(None);
    }
    // picks that are not the joint's own two faces (a groove picked on its walls, as the weld tool
    // takes them, F10): the seam between the plates, in the middle of the gap; else the corner the
    // faces make, else the saved point, as one face picked
    let mut seam = groove_seam(settings, [pa, pb], DEFAULT_REACH_MM)?;
    if seam.is_empty() && wide > DEFAULT_REACH_MM {
        seam = groove_seam(settings, [pa, pb], wide)?;
    }
    if let (false, Some(from), Some(to)) = (seam.is_empty(), from, to) {
        return Ok(tie_over(settings, parts, &seam, Some([from, to])));
    }
    let tie = match root_tie(settings, parts, [pa, pb], wide) {
        Some(tie) => Some(tie),
        None => flat_against_tie(settings, parts, group, [pa, pb])?,
    };
    Ok(tie.or_else(|| corner_tie(settings, parts)).or_else(saved))
}

/// The tie over the stretches `of` of one joint, in order along it, the openings between them and all, its arrow by
/// default on a bead (W555); in the middle of the gap between the two `walls` picked, where given.
fn tie_over(settings: &WeldSettings, parts: &[(&str, &Body)], of: &[FoundJoint], walls: Option<[[f64; 3]; 2]>) -> Option<Tie> {
    let (first, last) = (of.first()?, of.last()?);
    let whole = FoundJoint { path: [first.path[0], last.path[1]], gap: [first.gap[0], last.gap[1]], ..first.clone() };
    let whole = if let Some([from, to]) = walls { mid_gap(whole, from, to) } else { whole };
    let rest = rest_on(&crate::weld_build::beads_along(settings, parts, of)).unwrap_or(0.5);
    Some(Tie { rest, ..tie_on(settings, &whole)? })
}

/// The tie in the corner the faces picked make where no straight joint of two parts is read
/// ([`crate::weld_build::corner_run`]).
fn corner_tie(settings: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Tie> {
    let (run, side) = crate::weld_build::corner_run(settings, parts)?;
    Tie::new(run, side)
}

/// The tie of a weld over the contact area of `a` and `b`, which lies hidden: on its rim, along the longest
/// straight joint of the two there, else at an edge of one that lies on the other all round (a round bar's end,
/// the rim of a shaft's bore). None where neither is.
fn rim_tie(settings: &WeldSettings, [a, b]: [&Body; 2]) -> Result<Option<Tie>> {
    use crate::weld_build::TOUCH;
    let length = |j: &FoundJoint| place::length([0, 1, 2].map(|k| j.path[1][k] - j.path[0][k]));
    let straight = find_joints([a, b], TOUCH)?.into_iter().filter(|j| j.arc.is_none());
    if let Some(joint) = straight.max_by(|x, y| length(x).total_cmp(&length(y))) {
        return Ok(tie_on(settings, &joint));
    }
    for (body, other) in [(a, b), (b, a)] {
        for (faces, points) in body.edge_faces_and_points() {
            let Some(&at) = points.first() else { continue };
            if other.nearest_distances(&points).iter().any(|d| *d > TOUCH) {
                continue;
            }
            // (out between the edge's two faces, as an edge's own tie)
            let mut side = [0.0; 3];
            for face in faces {
                let Some(n) = body.face_normal_at(face as usize, at)? else { return Ok(None) };
                side = [side[0] + n.x, side[1] + n.y, side[2] + n.z];
            }
            return Ok(Tie::new([[at.x, at.y, at.z]; 2], side));
        }
    }
    Ok(None)
}

/// The tie on `joint`: its leader from the weld's own side, or from across the joint.
/// (That is the arrow side always, across from a weld on the other side alone: W625.)
fn tie_on(_settings: &WeldSettings, joint: &FoundJoint) -> Option<Tie> {
    Tie::new(joint.path, joint.air)
}

/// The tie of a weld not picked on two faces (W110): the run its builder lays it on, so the arrow
/// slides along the bead. For an edge of a butt weld's seam the flush joint along that edge, in the
/// middle of the gap, on the side of the plates clicked; else the straight joint its picks name
/// (a butt weld's a T's corner); else the first edge picked, along the other part. None where no
/// straight run is read.
fn picked_tie(settings: &WeldSettings, parts: &[(&str, &Body)], group: &str) -> Result<Option<Tie>> {
    let picks = settings.picks.get(group).map_or(&[][..], Vec::as_slice);
    let part = |pick: &WeldPick| parts.iter().position(|(n, _)| pick.body.as_deref() == Some(*n));
    let lead = picks.iter().find_map(|p| Some((p, p.edge?, p.index?, parts.get(part(p)?)?.1)));
    let other = lead.and_then(|(pick, ..)| {
        let (i, to) = match picks.iter().find(|p| p.body != pick.body) {
            Some(p) => part(p).zip(saved_point(p))?,
            None => crate::weld_build::other_plate(settings, group, parts).ok().flatten()?,
        };
        Some((parts.get(i)?.1, to))
    });
    if settings.weld_type == "butt"
        && let (Some((_, from, edge, body)), Some((second, to))) = (lead, other)
        && let seams = find_joints([body, second], DEFAULT_REACH_MM)?
        && let Some(seam) = seams.iter().find(|j| j.arc.is_none() && j.kind == JointKind::Flush && j.edge == (0, edge))
    {
        return Ok(tie_over(settings, parts, &openings::mates(&seams, seam), Some([from, to])));
    }
    let kind = match settings.weld_type.as_str() {
        "tack" => None,
        "edge" => Some(JointKind::Flush),
        _ => Some(JointKind::InsideCorner),
    };
    let joint = crate::weld_build::symbol_joint(settings, parts, kind).or_else(|| {
        // (tacks picked by a face alone, away from their joint, are laid on the one a fillet reads there)
        let by_face = settings.weld_type == "tack" && lead.is_none();
        let as_fillet = by_face.then(|| WeldSettings { weld_type: "fillet".into(), ..settings.clone() })?;
        crate::weld_build::symbol_joint(&as_fillet, parts, Some(JointKind::InsideCorner))
    });
    if let Some(joint) = joint {
        return Ok(tie_over(settings, parts, &joint, None));
    }
    Ok(lead.and_then(|(_, _, edge, body)| edge_tie(body, edge, other.map(|(second, _)| second))))
}

/// The tie of a weld picked on two flat faces, of `a` and of `b`, that lie flat against each other and so make no
/// joint themselves (a pad's top and its plate's): the run its builder reads from them ([`picked_tie`]), not the
/// click (W473). None for a butt weld ([`root_tie`]), other faces, or a weld that saved which of several runs it
/// is on.
fn flat_against_tie(settings: &WeldSettings, parts: &[(&str, &Body)], group: &str, [a, b]: [&Body; 2]) -> Result<Option<Tie>> {
    let normal = |pick: &WeldPick, body: &Body| body.face_plane_normal(pick.index?).ok().flatten().map(|n| n.value);
    let flat = match settings.picks.get(group).map_or(&[][..], Vec::as_slice) {
        // (the cosine the fillet builder reads such a pair by)
        [p, q] => normal(p, a).zip(normal(q, b)).is_some_and(|(n, m)| (0..3).map(|k| n[k] * m[k]).sum::<f64>().abs() > 0.9),
        _ => false,
    };
    if settings.weld_type == "butt" || settings.contact.is_some() || !flat {
        return Ok(None);
    }
    picked_tie(settings, parts, group)
}

/// Where a butt weld picked on faces with no flush seam between its plates `a` and `b` is tied
/// (W110): a T's corner at the root, whichever plate is picked; else (a double-V) the longest
/// straight edge of a face picked that lies within `reach` of the other plate. None for another
/// weld, one that saved which of several runs it is on (as `groove_seam`), or no such run.
fn root_tie(settings: &WeldSettings, parts: &[(&str, &Body)], [a, b]: [&Body; 2], reach: f64) -> Option<Tie> {
    if settings.weld_type != "butt" || settings.contact.is_some() {
        return None;
    }
    if let Some(corner) = crate::weld_build::symbol_joint(settings, parts, Some(JointKind::InsideCorner)) {
        return tie_over(settings, parts, &corner, None);
    }
    let length = |tie: &Tie| place::length([0, 1, 2].map(|k| tie.run[1][k] - tie.run[0][k]));
    settings.picks.get("groove")?.iter().zip([(a, b), (b, a)]).find_map(|(pick, (body, other))| {
        let face = pick.face.and(pick.index)?;
        let edges = body.edge_faces_and_points();
        edges
            .iter()
            .enumerate()
            .filter(|(_, (faces, pts))| faces.iter().any(|&f| f as usize == face) && !pts.is_empty())
            .filter(|(_, (_, pts))| other.nearest_distances(pts).iter().all(|&d| d <= reach))
            .filter_map(|(edge, _)| edge_tie(body, edge, Some(other)))
            .max_by(|x, y| length(x).total_cmp(&length(y)))
    })
}

/// The tie along straight edge `edge` of `body`, as far as `other` lies beside it, its side out
/// between the edge's faces (never along the edge, as up is on an upright one). None for a curved
/// edge.
fn edge_tie(body: &Body, edge: usize, other: Option<&Body>) -> Option<Tie> {
    solidcraft_kernel::datum::edge_line(body, edge).ok()?;
    let mut run = crate::weld_fillet::edge_ends(body, edge)?.map(|v| [v.x, v.y, v.z]);
    let middle = place::at(run, 0.5);
    let mut side = [0.0; 3];
    for face in body.edge_faces_and_points().into_iter().nth(edge)?.0 {
        let n = body.face_normal_at(face as usize, middle.into()).ok().flatten()?;
        side = [side[0] + n.x, side[1] + n.y, side[2] + n.z];
    }
    if let Some(other) = other {
        let d: [f64; 3] = std::array::from_fn(|k| run[1][k] - run[0][k]);
        let long: f64 = d.iter().map(|v| v * v).sum();
        let (mut from, mut to) = (f64::INFINITY, f64::NEG_INFINITY);
        for p in other.edge_faces_and_points().iter().flat_map(|(_, pts)| pts) {
            let t = solidcraft_kernel::affine::distance_along(run[0], d, [p.x, p.y, p.z]) / long;
            (from, to) = (from.min(t), to.max(t));
        }
        let (from, to) = (from.max(0.0), to.min(1.0));
        // a part past the edge's end leaves nothing beside it: the whole edge
        if to - from > 1e-9 {
            run = [place::at(run, from), place::at(run, to)];
        }
    }
    Tie::new(run, side)
}

/// Lengths and gaps this close count as the same, mm (as the builder tells a square gap's sides).
const SAME_MM: f64 = 0.1;

/// The seam a butt weld picked on its groove's walls runs along (F10): of the straight flush
/// joints between `parts` within `reach`, the longest (the groove's length, not a plate's end
/// across its thickness), then the widest open (a V opens widest on its arrow side), then the
/// upper by Z, X, Y (a square gap's arrow side, as the builder reads it): that seam's stretches, in
/// order along it, where openings cut it ([`openings::mates`]). None for another weld,
/// one that saved which of several runs it is on (`contact`: never moved onto another), no
/// such joint, and a T, whose parts have a longer corner between them: they are flush at its ends only.
/// shortcut: one groove between the two parts; take the seam nearest the picks if two plates
/// with two grooves between them show the symbol on the wrong one.
fn groove_seam(settings: &WeldSettings, parts: [&Body; 2], reach: f64) -> Result<Vec<FoundJoint>> {
    if settings.weld_type != "butt" || settings.contact.is_some() {
        return Ok(Vec::new());
    }
    let straight = find_joints(parts, reach)?.into_iter().filter(|j| j.arc.is_none());
    let (runs, corners): (Vec<FoundJoint>, Vec<FoundJoint>) = straight.partition(|j| j.kind == JointKind::Flush);
    let length = |j: &FoundJoint| place::length([0, 1, 2].map(|k| j.path[1][k] - j.path[0][k]));
    let open = |j: &FoundJoint| (j.gap[0] + j.gap[1]) / 2.0;
    let longest = runs.iter().map(length).fold(0.0, f64::max);
    if corners.iter().any(|j| length(j) > longest + SAME_MM) {
        return Ok(Vec::new());
    }
    let long = |j: &FoundJoint| length(j) >= longest - SAME_MM;
    let widest = runs.iter().filter(|&j| long(j)).map(open).fold(f64::NEG_INFINITY, f64::max);
    let up = |j: &FoundJoint| [2, 0, 1].map(|k| j.air[k]);
    let seam = runs.iter().filter(|&j| long(j) && open(j) >= widest - SAME_MM).max_by(|x, y| {
        let (u, v) = (up(x), up(y));
        (0..3).find(|&k| (u[k] - v[k]).abs() > SAME_MM).map_or(std::cmp::Ordering::Equal, |k| u[k].total_cmp(&v[k]))
    });
    Ok(seam.map_or_else(Vec::new, |seam| openings::mates(&runs, seam)))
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
/// arrow slides along the weld like any other, and so is any weld along a joint picked on an edge
/// (W110); at its saved point only where no straight run is read.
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

/// What the arrow of the weld's symbol slides along where its joint turns or goes on over several picks (W625):
/// `Placement::along` is then a part of this course's length. None: along the tie's own run.
pub fn weld_course(settings: &WeldSettings, parts: &[(&str, &Body)]) -> Option<crate::weld_build::SymbolCourse> {
    if let Some(course) = crate::weld_build::asked_whole(settings, parts, weld_course) {
        return course;
    }
    // (in a corner's cutout the arrow stays on the side clicked, w611)
    if crate::weld_build::clicked_from(settings, parts).is_some() {
        return None;
    }
    crate::weld_build::symbol_course(settings, parts)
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
    spot_points(settings).into_iter().filter_map(|p| Tie::new([p, p], UP)).collect()
}

/// Where the spots of a spot weld are ([`spot_ties`]), in the order they are laid.
pub fn spot_points(settings: &WeldSettings) -> Vec<[f64; 3]> {
    spot_picks(settings).into_iter().filter_map(saved_point).collect()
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
