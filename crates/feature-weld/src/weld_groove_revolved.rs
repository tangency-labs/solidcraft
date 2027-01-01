//! Groove welds round a joint that turns about an axis (#18500, T49): two tubes end to end, the
//! pipe butt weld. The section is read in a plane through the axis and turned a whole turn about
//! it.
//!
//! Each part's groove faces as one chain from the toe ([`chain`], as for straight joints); the
//! axis every groove face and outer face of both parts is turned about ([`common_axis`], proved
//! within the zone tolerance); each face's section in the plane through the axis and the left
//! part's toe ([`revolved_face_section`], in closed form: lines and arcs; a T joint's through part, a
//! flange or a plate the pipe stands on, gives its one face); the channel between the
//! walls filled ([`fill_channel`]) and turned a whole turn ([`revolve`], exact). Nothing writes to
//! a part.
//!
//! | Rust                       | What it is                                      |
//! |----------------------------|-------------------------------------------------|
//! | [`revolved_groove_weld`]   | The weld round the joint                        |
//! | [`RevolvedGrooveWeld`]     | What it gives                                   |
//! | [`RevolvedRefusal`]        | Why a joint round an axis is refused            |
//!
//! # Not covered
//!
//! A groove that runs part way round (a bend's arc between straight stretches) is refused
//! ([`RevolvedRefusal::NotAllRound`]): the line and arc joints come in the next PR (Q218). Tubes off
//! one axis by more than the zone tolerance are refused naming the face (Q219); the build with a
//! notice comes with T202. A section that changes round the joint is not built (Q217).

use std::f64::consts::TAU;

use cad_geom::blended_curve;
use cad_geom::fold::{Fold, way_off};
use cad_values::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel::{
    AxialPiece, Body, BoolOp, ChannelFill, CommonAxis, Contour, FaceSurface, FillOptions, KernelError, affine, boolean, common_axis, edge_circle,
    face_surface, fill_channel, revolve, revolved_face_section, same_surface,
};

use crate::weld_build::{TOUCH, toe_runs};
use crate::weld_groove::{
    ALLOWANCE, Chain, DRIFT, GroovePick, GrooveRefusal, JointPart, MARK_HEIGHT, Seam, TFillet, WeldNote, apart, chain, ends, fill_from_root, lowest,
    near, reversed, run_section, stem_first, walls_at_gap, wedge_fill, weld_note, zone_tolerance,
};
use crate::weld_groove_broken::{Axis, Broken, Cuts};
use crate::weld_inspected::Prepared;
use crate::weld_mitre::RUN_OUT_LIFT;
use crate::weld_tolerance::butt_gap_past;

/// Why a groove round an axis is refused.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum RevolvedRefusal {
    /// As for a straight joint: the picks ([`chain`]), the fill ([`GrooveRefusal::Fill`], with the
    /// size that builds) and the kernel's calls.
    #[error(transparent)]
    Groove(#[from] GrooveRefusal),
    /// Face `face` of a part (a groove face or its outer face) is not turned about the axis the
    /// first of the faces' axes gives, within the zone tolerance, and no other face's axis holds
    /// them all ([`common_axis`]): tubes off one axis, or a face of another shape.
    #[error("{part}: one of its faces at the groove is not turned about the joint's axis")]
    NotAboutTheAxis { part: JointPart, face: usize },
    /// The faces give no axis: every one is a plane or a sphere.
    #[error("the faces give no axis for the joint")]
    AxisUndetermined,
    /// Face `face` of a part is no plane or analytic surface turned about an axis (a spline that
    /// may only follow one): it is not taken unproved.
    #[error("{part}: one of its faces at the groove could not be shown to be round about an axis")]
    FaceNotProved { part: JointPart, face: usize },
    /// Face `face` of a part does not run all the way round the axis: an edge of it is not closed.
    /// A groove part way round is not built yet.
    #[error("{part}: one of its faces at the groove does not run all the way round the joint: not built yet")]
    NotAllRound { part: JointPart, face: usize },
    /// Groove face `face` of a part gives no one line or arc on the toe's side of the axis that
    /// starts where the wall before it ends ([`revolved_face_section`]): an edge held as the
    /// intersection of two surfaces, or faces that do not meet in the section.
    #[error("{part}: one of its faces at the groove gives no section through the joint's axis")]
    NoSection { part: JointPart, face: usize },
    /// A square end standing on a plate or a flange with no gap: nothing to fill.
    #[error("there is no groove to fill: the parts meet with no gap (a T joint). Weld the foot with a fillet, or cut a groove (bevel, V, J)")]
    ShutT,
}

impl From<KernelError> for RevolvedRefusal {
    fn from(e: KernelError) -> Self {
        Self::Groove(GrooveRefusal::Kernel(e))
    }
}

impl From<affine::AffineRefused> for RevolvedRefusal {
    fn from(e: affine::AffineRefused) -> Self {
        Self::Groove(GrooveRefusal::Placement(e))
    }
}

type Result<T> = std::result::Result<T, RevolvedRefusal>;

/// A groove weld round an axis: its body and what built it.
#[derive(Debug)]
pub struct RevolvedGrooveWeld {
    /// The weld's body: the fill turned a whole turn about the axis.
    pub body: Body,
    /// The plane the section lies in: its origin on the axis, its `x` along the axis from the left
    /// part to the right one, its `y` out from the axis through the left part's toe (in towards
    /// the axis for a weld made from the bore, so the weld's face is on top).
    pub section: Plane,
    /// The axis's direction in `section`, through its origin: its `x` (1, 0), or its `y` (0, 1)
    /// for a disc in a ring, whose section has `x` along the radius from the left part's toe to
    /// the right one's and `y` along the axis to the weld's face.
    pub turn: Vec2,
    /// The section's fill: its region in `section`, its depths and notes (in the kernel's words;
    /// [`RevolvedGrooveWeld::notes`] says them in weld words).
    pub fill: ChannelFill,
    /// The zone tolerance it was built with (a concave face's dip within it is no warning).
    zone: f64,
}

impl RevolvedGrooveWeld {
    /// The fill's notes in weld words, as [`crate::weld_groove::GrooveWeld::notes`] says them.
    #[must_use]
    pub fn notes(&self) -> Vec<WeldNote> {
        self.fill.notes.iter().map(|note| weld_note(note, self.zone)).collect()
    }
}

/// The weld that fills the groove between the two picks all the way round their common axis, as
/// `options` asks.
///
/// Every groove face and outer face of both parts must be turned about one axis within the zone
/// tolerance ([`common_axis`]: cylinders, cones, tori, spheres on it, planes square to it) and run
/// all the way round it (every edge of it closed); every edge of each groove face must be a whole
/// circle about the axis ([`edge_circle`]: a hole or a cut in the face is refused). The section is
/// read in the plane through the axis and the left part's toe: each groove face's line or arc on the toe's
/// side of the axis ([`revolved_face_section`]), from the toe in chain order (each toe placed by
/// its circle, so a tube's turn about the axis changes nothing), each starting where the one
/// before ends. A weld made from the bore (its toe nearer the axis than its root) is read
/// mirrored, its face on top. The depth is measured along the radius where both outer faces are
/// cylinders, else from the chord between the toes.
/// The fill is turned a whole turn ([`revolve`]). The order of the two picks changes only the
/// section plane's `x`.
///
/// # Errors
/// The errors of [`chain`] for either pick; [`RevolvedRefusal::NotAboutTheAxis`],
/// [`RevolvedRefusal::AxisUndetermined`], [`RevolvedRefusal::FaceNotProved`],
/// [`RevolvedRefusal::NotAllRound`], [`GrooveRefusal::GrooveFaceInterrupted`] for a groove face
/// with an edge that is no circle about the axis, [`RevolvedRefusal::NoSection`];
/// [`GrooveRefusal::Fill`]
/// with the size that builds. The errors of the kernel calls otherwise.
pub fn revolved_groove_weld(picks: [&GroovePick<'_>; 2], options: &FillOptions) -> Result<RevolvedGrooveWeld> {
    let mut filled = revolved_groove_fill(picks, options)?;
    if let Some((why, _)) = filled.broken.take() {
        return Err(why);
    }
    Ok(RevolvedGrooveWeld { body: filled.turned()?, section: filled.section, turn: filled.turn, fill: filled.fill, zone: filled.zone })
}

/// A groove round an axis filled in its section, not turned yet: [`RevolvedGrooveWeld`]'s fields.
#[derive(Debug)]
pub(crate) struct RevolvedFill {
    pub section: Plane,
    pub turn: Vec2,
    pub fill: ChannelFill,
    zone: f64,
    /// Where the left and the right wall start at the parts' outer faces, and where they end.
    toe: [Vec2; 2],
    root: [Vec2; 2],
    /// How the parts' faces on the side welded leave the seam, where their ends touch.
    pub fold: Fold,
    /// Where holes or notches interrupt the groove: why it does not run all the way round, and what they
    /// leave of it. The fill and what is turned from it are whole ([`crate::weld_groove_broken`]).
    pub broken: Option<(RevolvedRefusal, Broken)>,
    /// The groove as it is cut in the parts (W70); `None` where square ends touch.
    pub prepared: Option<Prepared>,
}

/// The preparation of a groove cut from both faces of round parts, whose picks from the `arrow` side and from the `other`
/// one name the groove faces that open there, and whether it lies between the ends of tubes. `None` where a side does not
/// read, or square ends touch.
pub(crate) fn prepared_from_both(arrow: [&GroovePick<'_>; 2], other: [&GroovePick<'_>; 2]) -> Option<(Prepared, bool)> {
    let flat = FillOptions { run_out: None, face: Contour::Flat, second_face: None, depth: None };
    let side = |picks| {
        let read = revolved_groove_fillet_fill(picks, &flat, None, None).ok()?;
        Some((read.prepared?, read.between_tubes()))
    };
    let ((near, tubes), (far, _)) = (side(arrow)?, side(other)?);
    Some((near.and_other_side(&far), tubes))
}

impl RevolvedFill {
    /// [`RevolvedGrooveWeld::notes`].
    pub fn notes(&self) -> Vec<WeldNote> {
        self.fill.notes.iter().map(|note| weld_note(note, self.zone)).collect()
    }

    /// Where the weld lies on parts whose square ends touch: on the face welded, as thick as the left wall.
    pub fn seam(&self) -> Seam {
        let [toe, _] = self.toe;
        Seam { at: toe, normal: Vec2::new(0.0, 1.0), thickness: (toe - self.root[0]).y.abs(), step: 0.0 }
    }

    /// Whether the groove lies between the ends of tubes: not round a disc in a hole, nor between solid bars.
    pub(crate) fn between_tubes(&self) -> bool {
        self.turn.x != 0.0 && !self.to_the_axis()
    }

    /// Whether the groove runs in to the axis (solid bars): it has no back.
    pub fn to_the_axis(&self) -> bool {
        self.turn.x != 0.0 && self.root.iter().any(|p| p.y.abs() <= self.zone * ALLOWANCE)
    }

    /// The run on the back of the groove (a pipe's bore, or its outside for a weld made from the bore; a
    /// disc's underside), all the way round, as [`crate::weld_groove::GrooveWeld::back_run`]'s between
    /// plates: centred on the root, as wide as the thinner part's seam mark, flat or with `height` convex
    /// that high. `None` where the parts' backs are not level there beside the root out to its edges, it
    /// would reach the axis, or it is higher than half a circle.
    ///
    /// # Errors
    /// The errors of the kernel calls.
    pub fn back_run(&self, picks: [&GroovePick<'_>; 2], height: Option<f64>) -> Result<Option<Body>> {
        let Some(seam) = self.behind(picks)? else { return Ok(None) };
        let ([l, r], half) = (self.root, seam.mark_width() / 2.0);
        let ends = [(seam.at.x - half).min(l.x), (seam.at.x + half).max(r.x)];
        let Some(section) = run_section(ends, seam.at.y, height) else { return Ok(None) };
        self.turned_behind(picks, &section)
    }

    /// The seam on the back of the groove, in the section: at the middle of the root on the parts' backs, looking away
    /// from the weld. `None` where the two backs are not level there.
    ///
    /// # Errors
    /// The errors of the kernel calls.
    pub(crate) fn behind(&self, picks: [&GroovePick<'_>; 2]) -> Result<Option<Seam>> {
        let tol = self.zone * ALLOWANCE;
        let [o, x, y] = [self.section.origin, self.section.x, self.section.y].map(|v| [v.x, v.y, v.z]);
        let at = |p: Vec2| affine::parallelogram_point(o, x, y, p.x, p.y);
        // each part's thickness, 1 mm in from its toe (parts that touch at the root end their walls there)
        let mut backs = [(0.0, 0.0); 2];
        for (((back, pick), toe), aside) in backs.iter_mut().zip(picks).zip(self.toe).zip([-1.0, 1.0]) {
            let hits = pick.part.face_hits_by_ray(at(Vec2::new(toe.x + aside, toe.y + 1.0)), y.map(|v| -v))?;
            let Some(top) = hits.first().filter(|h| h.face == pick.outer) else { return Ok(None) };
            let Some(under) = hits.iter().find(|h| h.distance > top.distance + tol) else { return Ok(None) };
            let thickness = under.distance - top.distance;
            *back = (toe.y - thickness, thickness);
        }
        let [(level, left), (other, right)] = backs;
        if (level - other).abs() > tol {
            return Ok(None);
        }
        let [l, r] = self.root;
        let at = Vec2::new(((l + r) / 2.0).x, level);
        Ok(Some(Seam { at, normal: Vec2::new(0.0, -1.0), thickness: left.min(right), step: 0.0 }))
    }

    /// The run of `section` on the parts' backs ([`Self::behind`]), turned all the way round. `None` where a back is not
    /// level out to its edges, or it would reach the axis.
    ///
    /// # Errors
    /// The errors of the kernel calls.
    pub(crate) fn turned_behind(&self, picks: [&GroovePick<'_>; 2], section: &Region2) -> Result<Option<Body>> {
        let tol = self.zone * ALLOWANCE;
        let [o, x, y] = [self.section.origin, self.section.x, self.section.y].map(|v| [v.x, v.y, v.z]);
        let at = |p: Vec2| affine::parallelogram_point(o, x, y, p.x, p.y);
        let reach = |way: Vec2| affine::region_extent_along(section, way, 1e-9);
        let (Some((lo, hi)), Some((low, level))) = (reach(Vec2::new(1.0, 0.0)), reach(Vec2::new(0.0, 1.0))) else { return Ok(None) };
        // shortcut: a back level beside the root is told at the run's two edges
        for (pick, edge) in picks.into_iter().zip([lo, hi]) {
            let on = at(Vec2::new(edge, level));
            if pick.part.nearest_face(Vec3::new(on[0], on[1], on[2])).is_none_or(|(d, _)| d > tol) {
                return Ok(None);
            }
        }
        // the run on one side of the axis it is turned about
        let clear = if self.turn.x == 0.0 { lo * hi > 0.0 } else { level * low > 0.0 };
        if !clear {
            return Ok(None);
        }
        self.turned_about(section).map(Some)
    }

    /// The weld's body: the fill turned a whole turn about the axis.
    pub fn turned(&self) -> Result<Body> {
        self.turned_about(&self.fill.region)
    }

    /// `region` of the section turned a whole turn about the axis.
    fn turned_about(&self, region: &Region2) -> Result<Body> {
        let mut made = revolve(&self.section, std::slice::from_ref(region), Vec2::new(0.0, 0.0), self.turn, TAU)?;
        match (made.pop(), made.is_empty()) {
            (Some(body), true) => Ok(body),
            _ => Err(GrooveRefusal::Invalid("the turned fill is not one body").into()),
        }
    }
}

/// [`revolved_groove_weld`] before its fill is turned: turning it is most of a round groove's time,
/// and a weld laid in passes turns each of them, never the whole.
///
/// # Errors
/// As [`revolved_groove_weld`].
pub(crate) fn revolved_groove_fill(picks: [&GroovePick<'_>; 2], options: &FillOptions) -> Result<RevolvedFill> {
    revolved_groove_fillet_fill(picks, options, None, None)
}

/// [`revolved_groove_fill`], and with `fillet` a fillet over a T joint's groove as one body
/// ([`crate::weld_groove::groove_fillet_weld`] round an axis). `gap`: the root gap asked, not the parts' own ([`walls_at_gap`]).
///
/// A part whose only groove face is its outer face is a T joint's through part: the flange or plate
/// a pipe stands on, or the pipe that runs on through a plate's bevelled hole.
///
/// # Errors
/// As [`revolved_groove_weld`]; [`RevolvedRefusal::ShutT`]; [`GrooveRefusal::GrooveFaceInterrupted`]
/// where the through part's face is not whole under the weld; those of
/// [`crate::weld_groove::groove_fillet_weld`] with a fillet. A groove face that holes or notches interrupt
/// is no error ([`RevolvedFill::broken`]) but where the groove does not fill for another reason.
pub(crate) fn revolved_groove_fillet_fill(
    picks: [&GroovePick<'_>; 2],
    options: &FillOptions,
    fillet: Option<TFillet>,
    gap: Option<f64>,
) -> Result<RevolvedFill> {
    let mut refused = None;
    let filled = fill_round(picks, options, (fillet, gap), &mut refused);
    // (a face too high is told as such: it is built lower)
    filled.map_err(|e| if matches!(e, RevolvedRefusal::Groove(GrooveRefusal::Fill { .. })) { e } else { refused.unwrap_or(e) })
}

/// [`revolved_groove_fillet_fill`]; `refused`: the first reason why the groove does not run all the way round.
fn fill_round(
    picks: [&GroovePick<'_>; 2],
    options: &FillOptions,
    (fillet, gap): (Option<TFillet>, Option<f64>),
    refused: &mut Option<RevolvedRefusal>,
) -> Result<RevolvedFill> {
    // a T joint's stem first
    let (picks, parts, through) = stem_first(picks)?;
    if fillet.is_some() && !through {
        return Err(GrooveRefusal::Invalid("a fillet over a groove needs a T joint: one part picks its outer face alone").into());
    }
    // the groove faces of each part, none of the through part's: its wall is read from the stem's
    let mut chains: Vec<Chain> = Vec::new();
    for (pick, part) in picks.into_iter().zip(parts).take(if through { 1 } else { 2 }) {
        chains.push(chain(&GroovePick { faces: &whole_rings(pick)?, ..*pick }, part)?);
    }
    // every face of the joint: left part first, groove faces from the toe, then the outer face
    let mut faces: Vec<(JointPart, &Body, usize)> = Vec::new();
    for ((pick, chain), part) in picks.into_iter().zip(&chains).zip(parts) {
        faces.extend(chain.faces().iter().chain([&pick.outer]).map(|&f| (part, pick.part, f)));
    }
    // each part's outer face, by its place in `faces`
    let mut outer_at: Vec<usize> = Vec::new();
    for chain in &chains {
        outer_at.push(outer_at.last().map_or(0, |at| at + 1) + chain.faces().len());
    }
    if through {
        faces.push((parts[1], picks[1].part, picks[1].outer));
    }
    let named = |i: usize| faces.get(i).map(|&(part, _, face)| (part, face)).ok_or(GrooveRefusal::Invalid("a face index the kernel does not have"));
    let reads: Vec<(&Body, usize)> = faces.iter().map(|&(_, body, f)| (body, f)).collect();
    // an outer face turned about another axis (an elbow's torus beside a pipe's end, WW4): the
    // axis the other faces give, its part's toe then proved a circle about it below. The face named
    // is not about the first axis tried, which may be the elbow's own: each outer face is left out
    // in turn, then both (two elbows end to end). One whose surface the kernel cannot prove turned, an elliptical
    // head's, likewise: its toe is what the weld needs of it (W681)
    let mut bent_outer: Vec<(JointPart, usize)> = Vec::new();
    let mut found = common_axis(&reads)?;
    if let CommonAxis::NotAbout { face } | CommonAxis::Unproved { face } = found {
        let one = outer_at.iter().filter(|&&i| i == face).chain(outer_at.iter().filter(|&&i| i != face)).map(|&i| vec![i]);
        for left_out in one.chain((outer_at.len() > 1).then(|| outer_at.clone())) {
            let rest: Vec<(&Body, usize)> = reads.iter().enumerate().filter(|(i, _)| !left_out.contains(i)).map(|(_, &r)| r).collect();
            let about = match common_axis(&rest)? {
                // (square ends alone give a direction, no place: the toe's own circle does)
                CommonAxis::Undetermined => match chains.first().and_then(|c| c.toe().first()).and_then(|&e| edge_circle(picks[0].part, e)) {
                    Some(c) => CommonAxis::About { origin: c.center.into(), axis: (*c.axis).into(), by: 0 },
                    None => continue,
                },
                about => about,
            };
            if matches!(about, CommonAxis::About { .. }) {
                bent_outer = left_out.iter().map(|&i| named(i)).collect::<std::result::Result<_, _>>()?;
                found = about;
                break;
            }
        }
    }
    let (origin, axis) = match found {
        CommonAxis::About { origin, axis, .. } => (origin, axis),
        CommonAxis::Undetermined => return Err(RevolvedRefusal::AxisUndetermined),
        CommonAxis::NotAbout { face } => {
            let (part, face) = named(face)?;
            return Err(RevolvedRefusal::NotAboutTheAxis { part, face });
        }
        CommonAxis::Unproved { face } => {
            let (part, face) = named(face)?;
            return Err(RevolvedRefusal::FaceNotProved { part, face });
        }
    };
    let left_toe = toe(picks[0], chains.first().map_or(&[][..], Chain::toe))?;
    let through_on = if through { face_surface(picks[1].part, picks[1].outer) } else { None };
    let toes = [
        left_toe,
        match (chains.get(1), through_on) {
            (Some(right), _) => toe(picks[1], right.toe())?,
            (None, Some(FaceSurface::Plane { point, .. })) => point.into(),
            _ => left_toe,
        },
    ];
    let zone = zone_tolerance()?;
    let tol = zone * ALLOWANCE;
    // x along the axis from the left part's toe to the right one's, y out through the left toe; where the two touch, from
    // the side the left part's outer face runs on to (W681)
    let along = toes.map(|toe| affine::distance_along(origin, axis, toe));
    let ends_of_left = picks[0].part.face_boundary_ends(&[picks[0].outer], axis.into()).ok().flatten();
    let runs_on = ends_of_left.map_or(0.0, |ends| ends.map(|p| affine::distance_along(origin, axis, p.into()) - along[0]).iter().sum::<f64>());
    let left_ahead = if (along[0] - along[1]).abs() <= tol && runs_on.abs() > tol { runs_on > 0.0 } else { along[0] > along[1] };
    let axis = if left_ahead { axis.map(|v| -v) } else { axis };
    let out = [toes[0][0] - origin[0], toes[0][1] - origin[1], toes[0][2] - origin[2]];
    let [_, radial] = affine::frame_axes(axis, out)?;
    let v = |[a, b, c]: [f64; 3]| Vec3::new(a, b, c);
    let section = Plane { origin: v(origin), x: v(axis), y: v(radial) };
    let at = |p: [f64; 3]| Vec2::new(affine::distance_along(origin, axis, p), affine::distance_along(origin, radial, p));
    // every edge of each groove face (seams aside, which are no rim) an arc about the axis, the
    // arcs of each circle a whole turn: a rim split where a hole's and a chamfer's seams lie
    // apart (the guide's BR11 ring plate) is still all round; a hole or a cut in the face is
    // refused (CodeRabbit on #23817), a face part way round not built yet. An outer face only at
    // its toe (a ring plate's top has a square outline). Each toe placed by its circle, on the
    // section's meridian whatever the tube's turn about the axis
    let [normal, _] = affine::frame_axes(radial, axis)?;
    let arc = |body: &Body, edge: usize| ring(body, edge, origin, [axis, radial, normal], tol);
    let circle = |body: &Body, edge: usize| arc(body, edge).map(|(at, _)| at);
    // each part's toe in the section, and the circles round each of its groove faces
    let mut read: Vec<(Vec2, Vec<Vec<Vec2>>)> = Vec::new();
    let mut cuts: Vec<Cuts> = Vec::new();
    for ((pick, chain), part) in picks.into_iter().zip(&chains).zip(parts) {
        // an outer face left out of the axis whose toe is off it too: that part is off the axis
        // (BR09: a tube 2 mm out of line, its square end's rims no circles about the axis); but an
        // elbow's bevel runs out on its bent skin along a line that strays from a circle a little
        // (0.09 mm on an 88 mm elbow 6 thick, B22-5): one section, its toe in the middle
        let bent = bent_outer.iter().find(|(bent, _)| *bent == part).copied();
        let round = chain.toe().first().and_then(|&e| circle(pick.part, e));
        let strayed = match (bent, round) {
            (Some(_), None) => strayed_toe(pick.part, chain.toe(), origin, [axis, radial, normal]).map(|(toe, _)| toe),
            _ => None,
        };
        if let (Some((part, face)), None, None) = (bent, round, strayed) {
            return Err(RevolvedRefusal::NotAboutTheAxis { part, face });
        }
        let mut circles: Vec<Vec<Vec2>> = Vec::new();
        let mut cut = Cuts::default();
        let topology = pick.part.topology();
        for &face in chain.faces() {
            // each circle (along the axis, radius) with the turn its arcs make
            let mut turns: Vec<(Vec2, f64)> = Vec::new();
            // the ends of the edges across the wall, along the slit of a rolled tube (B6-4)
            let mut slit: Vec<Vec2> = Vec::new();
            let pieces = ring_of(pick.part, face)?;
            for e in pick.part.rim_edges(&pieces)? {
                if strayed.is_some() && chain.toe().contains(&e) {
                    continue;
                }
                let Some((at, angle)) = arc(pick.part, e) else {
                    if let (Some((part, face)), Some(_)) = (bent, strayed) {
                        return Err(RevolvedRefusal::NotAboutTheAxis { part, face });
                    }
                    cut.edges.push(e);
                    let closed = topology.edge_vertices(e).is_some_and(|[start, end]| start == end);
                    if let [solidcraft_kernel::PathSeg::Line { a, b }] = solidcraft_kernel::edge_path(pick.part, e)?.as_slice() {
                        slit.extend([a, b].map(|p| {
                            let [along, up, side] = [axis, radial, normal].map(|d| affine::distance_along(origin, d, (*p).into()));
                            Vec2::new(along, (up * up + side * side).sqrt())
                        }));
                        continue;
                    }
                    refused.get_or_insert(if closed {
                        GrooveRefusal::GrooveFaceInterrupted { part, face }.into()
                    } else {
                        RevolvedRefusal::NotAllRound { part, face }
                    });
                    continue;
                };
                match turns.iter_mut().find(|(c, _)| near(*c, at, tol)) {
                    Some((_, sum)) => *sum += angle,
                    None => turns.push((at, angle)),
                }
            }
            // (a slit from circle to circle, no wider than a weld bridges: the bead runs on over it, as over
            // the long seam welded shut. shortcut: measured against the thickness of this face, not of the whole
            // wall; upgrade when a bevelled end with a wide slit is refused)
            let (least, most) = turns.iter().fold((f64::INFINITY, 0.0_f64), |(lo, hi), (c, _)| (lo.min(c.y), hi.max(c.y)));
            let bridged = if slit.is_empty() { 0.0 } else { butt_gap_past(most - least) };
            let across = slit.iter().all(|p| turns.iter().any(|(c, _)| near(*c, *p, tol)));
            if !across || turns.iter().any(|(c, sum)| *sum < TAU - bridged.max(tol) / c.y.max(tol)) {
                refused.get_or_insert(RevolvedRefusal::NotAllRound { part, face });
            }
            cut.faces.extend(pieces);
            cut.rims.extend(turns.iter().map(|&(c, _)| (c, bridged)));
            circles.push(turns.into_iter().map(|(at, _)| at).chain(strayed.filter(|_| circles.is_empty())).collect());
        }
        let Some(toe) = round.or(strayed) else {
            return Err(GrooveRefusal::Invalid("a chain with no toe edge").into());
        };
        read.push((toe, circles));
        cuts.push(cut);
    }
    let mut walls: [Vec<Seg2>; 2] = [Vec::new(), Vec::new()];
    for ((((pick, chain), part), (toe, circles)), wall) in picks.into_iter().zip(&chains).zip(parts).zip(&read).zip(&mut walls) {
        *wall = wall_of(pick, (chain.faces(), circles), part, &section, *toe, &at, tol)?;
    }
    // the through part's wall: along its face from beside the stem's toe to beside its root, short
    // of a hole in it a little wider than the pipe's bore
    let mut flush = false;
    if through {
        let (Some(first), Some(last)) = (walls[0].first(), walls[0].last()) else {
            return Err(GrooveRefusal::Invalid("a wall with no line or arc").into());
        };
        let (toe, root) = (ends(first).0, ends(last).1);
        let stem_flat = matches!(face_surface(picks[0].part, picks[0].outer), Some(FaceSurface::Plane { .. }));
        let line = match through_on {
            Some(FaceSurface::Plane { point, .. }) if !stem_flat => {
                let x = at(point.into()).x;
                let rims = picks[1].part.rim_edges(&[picks[1].outer])?.into_iter().filter_map(|e| circle(picks[1].part, e)).map(|c| c.y);
                let rims: Vec<f64> = rims.collect();
                flush = rims.iter().any(|r| (r - toe.y).abs() <= tol);
                let hole = rims.into_iter().filter(|&r| r > root.y + tol && r < toe.y - tol).fold(root.y, f64::max);
                Seg2::Line { a: Vec2::new(x, toe.y), b: Vec2::new(x, hole) }
            }
            Some(FaceSurface::Cylinder { radius, .. }) if stem_flat => Seg2::Line { a: Vec2::new(toe.x, radius), b: Vec2::new(root.x, radius) },
            _ => return Err(GrooveRefusal::StemOffThroughPart { part: parts[0] }.into()),
        };
        walls[1] = vec![line];
    }
    // a disc in a ring, both outer faces planes square to the axis (BR11): the walls stand side
    // by side across the radius, so the section is read with x along the radius from the left
    // toe to the right one and y along the axis to the face, and turned about its y axis
    // (or a plate's bevelled hole round a pipe that runs on through it)
    let across = picks.iter().take(chains.len()).all(|p| matches!(face_surface(p.part, p.outer), Some(FaceSurface::Plane { .. })));
    let (section, turn) = if across {
        let (Some(left), Some(right), Some(root)) = (walls[0].first(), walls[1].first(), walls[0].last()) else {
            return Err(GrooveRefusal::Invalid("a wall with no line or arc").into());
        };
        let [x, y] = cad_geom::section_points::quarter_turn_signs(ends(left).0, ends(right).0, ends(root).1);
        // (a disc that touches its ring: across from the disc to the ring, whose face runs on outward)
        let toe = ends(left).0;
        let beside = v(affine::parallelogram_point(origin, axis, radial, toe.x, toe.y + MARK_HEIGHT));
        let outer = || picks[0].part.nearest_face(beside).is_some_and(|(d, _)| d <= TOUCH);
        let x = if near(toe, ends(right).0, tol) && outer() { -1.0 } else { x };
        for s in walls.iter_mut().flatten() {
            *s = swapped(s, x, y).ok_or(GrooveRefusal::Invalid("an arc of the section the kernel cannot place"))?;
        }
        // a pipe or a bar let into the hole, its round side the wall, runs on past the plate: its wall
        // ends level with the other's root (a disc's, no larger than its face, slopes to it)
        for (k, (pick, chain)) in picks.into_iter().zip(&chains).enumerate() {
            let area = |f: usize| pick.part.face_area(f).ok().flatten().unwrap_or(0.0);
            let Some(level) = walls[1 - k].last().map(|s| ends(s).1.y) else { continue };
            if let [side] = *chain.faces()
                && area(side) > area(pick.outer)
                && let [Seg2::Line { a, b }] = walls[k].as_mut_slice()
                && b.y < level
            {
                // (along its own line: the side of a tapered bar leans)
                if a.y > level {
                    let across = Seg2::Line { a: Vec2::new(0.0, level), b: Vec2::new(1.0, level) };
                    if let Some(at) = affine::segment_crossings(&Seg2::Line { a: *a, b: *b }, &across).first() {
                        b.x = at.x;
                    }
                }
                b.y = level;
            }
        }
        (Plane { origin: v(origin), x: v(radial.map(|c| c * x)), y: v(axis.map(|c| c * y)) }, Vec2::new(0.0, 1.0))
    } else {
        // welded from the bore (the toe nearer the axis than the root): the section mirrored
        // across the axis and the plane's y turned in towards it, so the weld's face is on top
        // as the fill takes it, the body in the same place
        let root_y = walls[0].last().map_or(f64::NAN, |s| ends(s).1.y);
        let from_bore = walls[0].first().map_or(f64::NAN, |s| ends(s).0.y) < root_y;
        let section = if from_bore {
            for s in walls.iter_mut().flatten() {
                *s = mirrored(s);
            }
            Plane { y: v(radial.map(|c| -c)), ..section }
        } else {
            section
        };
        if !through {
            end_at_the_pipe_s_root(&mut walls, tol);
        }
        (section, Vec2::new(1.0, 0.0))
    };
    // the root gap asked: the walls move, the parts stay
    let walls = match gap {
        // (a groove that a hole or a slit opens is cut where the parts have it)
        Some(_) if refused.is_some() => return Err(GrooveRefusal::Invalid("a root gap asked on a groove that is not whole all the way round").into()),
        Some(gap) => {
            // (read off the section's own plane, where a turned part's seam may lie)
            let aside = |way: Vec3| v(affine::parallelogram_point([0.0; 3], [way.x, way.y, way.z], normal, 0.6, 0.8));
            let frame = if turn.x == 0.0 { Plane { x: aside(section.x), ..section } } else { Plane { y: aside(section.y), ..section } };
            let outside = turn.x != 0.0 && walls[0].first().is_some_and(|s| ends(s).0.y > 0.0);
            let floor = if outside { 0.0 } else { f64::NEG_INFINITY };
            walls_at_gap(picks, &frame, &walls, (gap, through, floor), zone)?
        }
        None => walls,
    };
    // the depth along the radius where both outer faces are cylinders (along the axis where both
    // are planes), else from the chord
    let cylinders = picks.iter().all(|p| matches!(face_surface(p.part, p.outer), Some(FaceSurface::Cylinder { .. })));
    let depth_normal = (!through && (cylinders || across)).then(|| Vec2::new(0.0, 1.0));
    let [left_wall, right_wall] = &walls;
    let ([Some(lf), Some(rf)], [Some(ll), Some(rl)]) = ([left_wall.first(), right_wall.first()], [left_wall.last(), right_wall.last()]) else {
        return Err(GrooveRefusal::Invalid("a wall with no line or arc").into());
    };
    let (toe, root) = ([ends(lf).0, ends(rf).0], [ends(ll).1, ends(rl).1]);
    // (a cone's face falls away from the seam or climbs from it: the bead lies on it, W681)
    let in_section = |p: Vec3| {
        let from = [section.origin.x, section.origin.y, section.origin.z];
        let to = |way: Vec3| affine::distance_along(from, [way.x, way.y, way.z], [p.x, p.y, p.z]);
        Vec2::new(to(section.x), to(section.y))
    };
    let skin = |k: usize| {
        let along = match face_surface(picks[k].part, picks[k].outer) {
            Some(FaceSurface::Cone { apex, .. }) => toe[k] - in_section(apex),
            // (square to its radius)
            Some(FaceSurface::Sphere { center, .. }) => {
                let out = toe[k] - in_section(center);
                Vec2::new(-out.y, out.x)
            }
            _ => Vec2::X,
        };
        way_off(along, k == 1)
    };
    let fold = Fold { at: toe[0], ways: [skin(0), skin(1)] };
    // the point `overlap` out from a toe along its part's skin, on the skin itself; `None` where the skin is not the same
    // there all the way round (a bevelled elbow), read at its four quarters
    let toe_on = |k: usize, overlap: f64| {
        let part = picks[k].part;
        let placed = |p: Vec2, out: Vec3| {
            let [o, x, y] = [section.origin, section.x, out].map(|v| [v.x, v.y, v.z]);
            Vec3::from(affine::parallelogram_point(o, x, y, p.x, p.y))
        };
        let from = placed(toe[k] + fold.ways[k] * overlap, section.y);
        let (_, face) = part.nearest_face(from)?;
        let on = in_section(part.point_lies_on_face(face, from, overlap).ok().flatten()?);
        let side = v(normal);
        let same = |out: Vec3| part.nearest_face(placed(on, out)).is_some_and(|(d, _)| d <= TOUCH);
        ([section.y, -section.y, side, -side].into_iter().all(same) && !near(on, toe[k], tol)).then_some(on)
    };
    // blended toes on skins that are no two cylinders: the kernel runs them out square to the depth alone, so the groove is
    // filled flat and the face laid on it here (W825). `None`: the kernel's fill, or its refusal
    let blended = || -> Result<Option<ChannelFill>> {
        let Contour::ConvexBlended { height, overlap } = options.face else { return Ok(None) };
        if depth_normal.is_some() || options.depth.is_some() || height.min(overlap) <= zone {
            return Ok(None);
        }
        // (skins at an angle: one curve from the one round to the other, H128)
        use cad_geom::vec_geom::Vec2Geom as _;
        let turned = blended_curve::turns_in(fold.ways[0] * -1.0, fold.ways[1]);
        let out = if turned { blended_curve::foot(height, overlap, toe[0].dist(toe[1])) } else { overlap };
        let (Some(a), Some(b)) = (toe_on(0, out), toe_on(1, out)) else { return Ok(None) };
        let mut fill = match fill_channel(left_wall, right_wall, None, &FillOptions { face: Contour::Flat, ..*options })? {
            Ok(fill) => fill,
            Err(refusal) => return Err(GrooveRefusal::Fill { why: refusal.why, fit: refusal.fit }.into()),
        };
        if turned {
            return Ok(toe_runs::laid_over(&mut fill.region, toe, [a, b], tol).map(|()| fill));
        }
        let Some(region) = blended_over(&fill.region, toe, [a, b], height, tol) else { return Ok(None) };
        fill.region = region;
        Ok(Some(fill))
    };
    // square ends that touch (a pipe butted to an elbow, WW4): no groove, a flat seam mark round
    // the arrow side as between plates (brett19 on #18500)
    let shut = apart(left_wall, right_wall, tol).is_some_and(|g| g <= zone);
    // (a pipe on an end disc as wide as it is has the mark of two square ends)
    if through && shut && (!flush || fillet.is_some()) {
        return Err(if fillet.is_some() { GrooveRefusal::NoGrooveUnderFillet.into() } else { RevolvedRefusal::ShutT });
    }
    let fill = if through && !shut {
        t_fill([left_wall, right_wall], picks, parts, (&section, turn), options, fillet, zone)?
    } else if let (Some(first), Some(last), true) = (left_wall.first(), left_wall.last(), shut) {
        let (toe, root) = (ends(first).0, ends(last).1);
        let width = Seam { at: toe, normal: Vec2::new(0.0, 1.0), thickness: cad_geom::section_points::drop_to(toe, root), step: 0.0 }.mark_width();
        let region = Region2 { outer: Loop2::polygon(&fold.strip(width / 2.0, MARK_HEIGHT)), holes: Vec::new() };
        ChannelFill { region, channel_depth: 0.0, filled_depth: 0.0, through: false, notes: Vec::new() }
    } else if let Some(fill) = blended()? {
        fill
    } else {
        // (a depth from the bottom up)
        let low = lowest([left_wall, right_wall], depth_normal, options, tol);
        let ([left, right], options) =
            low.as_ref().map_or(([left_wall.as_slice(), right_wall.as_slice()], options), |low| (low.walls(), &low.options));
        match fill_channel(left, right, depth_normal, options)? {
            Ok(mut fill) => {
                fill.notes.extend(low.and_then(|low| low.told));
                fill
            }
            Err(refusal) => return Err(GrooveRefusal::Fill { why: refusal.why, fit: refusal.fit }.into()),
        }
    };
    let broken = refused.clone().zip(read.first()).map(|(why, (edge, _))| {
        let walls = picks.iter().map(|p| p.part.clone()).zip(cuts).collect();
        (why, Broken { axis: Axis { origin, along: axis, out: radial, side: normal }, toe: *edge, walls, tol })
    });
    let [o, across_it, up] = [section.origin, section.x, section.y].map(|v| [v.x, v.y, v.z]);
    let place = |p: Vec2| affine::parallelogram_point(o, across_it, up, p.x, p.y);
    let prepared = if shut { None } else { Prepared::read(picks, &walls, [through, !through], &place, up.map(|v| -v), tol) };
    Ok(RevolvedFill { section, turn, fill, zone, toe, root, fold, broken, prepared })
}

/// The groove's fill `flat` between parts end to end, flat from the left toe `l` to the right one `r`, with a face `height` high on it whose toes run
/// out to `a` and `b` on the parts' skins: [`Fold::run_outs`]'s curves over a seam as wide as the groove, each leaving its own
/// skin by [`RUN_OUT_LIFT`], level at the crest over the middle. `None` where that would cut through a part's edge at the
/// groove (a low face over a skin that falls away steeply), or is higher than half its width.
fn blended_over(flat: &Region2, [l, r]: [Vec2; 2], [a, b]: [Vec2; 2], height: f64, tol: f64) -> Option<Region2> {
    use cad_geom::profile::Region2Geom as _;
    use cad_geom::vec_geom::Vec2Geom as _;
    let middle = l + (r - l) * 0.5;
    let seat = Fold { at: middle, ways: [way_off(a - middle, false), way_off(b - middle, true)] };
    let [left, right] = seat.ways;
    let half = (a.dist(middle) * left.x.abs()).min(b.dist(middle) * right.x.abs());
    if height > half {
        return None;
    }
    let (crest, out) = (seat.crest(half, height), seat.out());
    // from a toe towards its edge of the groove, turned `lift` off the skin, then level along `level` to the crest
    let rise = |toe: Vec2, edge: Vec2, lift: f64, level: Vec2| {
        let reach = toe.dist(middle) / 2.5;
        [toe + Vec2::from_angle((edge - toe).angle() + lift) * reach, crest + level * reach]
    };
    let [b1, b2] = rise(b, r, -RUN_OUT_LIFT, out.perp() * -1.0);
    let [a1, a2] = rise(a, l, RUN_OUT_LIFT, out.perp());
    let over = [Seg2::Cubic { p0: b, p1: b1, p2: b2, p3: crest }, Seg2::Cubic { p0: crest, p1: a2, p2: a1, p3: a }];
    // both edges of the groove lie under the curves
    let down = out * (-2.0 * half);
    let (la, lb) = (a + down, b + down);
    let below = vec![Seg2::Line { a: la, b: lb }, Seg2::Line { a: lb, b }, over[0], over[1], Seg2::Line { a, b: la }];
    let below = Region2 { outer: Loop2 { segs: below }, holes: Vec::new() };
    if ![l, r].into_iter().all(|edge| below.contains(edge + out * tol)) {
        return None;
    }
    // (counter-clockwise: the flat face runs from the right toe to the left one)
    let (at, from, to) = flat.outer.segs.iter().enumerate().find_map(|(i, s)| match *s {
        Seg2::Line { a: from, b: to } if near(from, r, tol) && near(to, l, tol) => Some((i, from, to)),
        _ => None,
    })?;
    let mut segs = flat.outer.segs.clone();
    drop(segs.splice(at..=at, [Seg2::Line { a: from, b }, over[0], over[1], Seg2::Line { a, b: to }]));
    Some(Region2 { outer: Loop2 { segs }, holes: Vec::new() })
}

/// The fill of a T joint's groove round an axis between the stem's wall and the through part's, with
/// `fillet` its wedge over it, in the section plane and its turn `(section, turn)`: the through part
/// whole under it all the way round, a hole or its edge there refused.
///
/// # Errors
/// As [`revolved_groove_fillet_fill`].
fn t_fill(
    [stem, face]: [&[Seg2]; 2],
    picks: [&GroovePick<'_>; 2],
    parts: [JointPart; 2],
    (section, turn): (&Plane, Vec2),
    options: &FillOptions,
    fillet: Option<TFillet>,
    zone: f64,
) -> Result<ChannelFill> {
    let tol = zone * ALLOWANCE;
    let (Some(toe), Some(&Seg2::Line { a: corner, b: root })) = (stem.first().map(|s| ends(s).0), face.first()) else {
        return Err(GrooveRefusal::Invalid("a T joint's walls that are not a groove beside a face").into());
    };
    // whether `part` is whole in the rectangle from `lo` to `hi`, just inside its face, all round
    let whole = |part: &Body, lo: Vec2, hi: Vec2| -> Result<bool> {
        let corners = [lo, Vec2::new(hi.x, lo.y), hi, Vec2::new(lo.x, hi.y)];
        let ring = Region2 { outer: Loop2::polygon(&corners), holes: Vec::new() };
        let made = revolve(section, &[ring], Vec2::new(0.0, 0.0), turn, TAU)?;
        for ring in &made {
            if boolean(ring, part, BoolOp::Cut)?.is_some() {
                return Ok(false);
            }
        }
        Ok(true)
    };
    let under = |from: f64, to: f64| whole(picks[1].part, Vec2::new(corner.x + tol, from + tol), Vec2::new(corner.x + MARK_HEIGHT, to - tol));
    if !under(root.y, corner.y)? {
        return Err(GrooveRefusal::GrooveFaceInterrupted { part: parts[1], face: picks[1].outer }.into());
    }
    let Some(fillet) = fillet else {
        // blended toes on a round stem: one curve from it round to the through part, where both go on beside the groove (H128)
        let on_plate = |foot: f64| under(corner.y, corner.y + foot).unwrap_or(false);
        if let Contour::ConvexBlended { height, overlap } = options.face
            && overlap > zone
            && lowest([stem, face], None, options, tol).is_none()
            && matches!(face_surface(picks[0].part, picks[0].outer), Some(FaceSurface::Cylinder { .. }))
            && let foot = blended_curve::foot(height, overlap, cad_geom::section_points::right_of(toe, corner))
            && let Some(foot) = toe_runs::longest(foot, on_plate).filter(|&foot| foot >= overlap)
            && whole(picks[0].part, Vec2::new(toe.x - overlap + tol, corner.y - MARK_HEIGHT), Vec2::new(toe.x - tol, corner.y - tol))?
        {
            let mut fill = fill_from_root([stem, face], None, &FillOptions { face: Contour::Flat, ..*options }, true)?;
            let out = [Vec2::new(toe.x - overlap, toe.y), Vec2::new(corner.x, corner.y + foot)];
            if toe_runs::laid_over(&mut fill.region, [toe, corner], out, tol).is_some() {
                return Ok(fill);
            }
        }
        return Ok(fill_from_root([stem, face], None, options, true)?);
    };
    if ![fillet.stem, fillet.through].iter().all(|&l| l.is_finite() && l > zone) {
        return Err(GrooveRefusal::Invalid("a fillet's legs must be finite and longer than the zone tolerance").into());
    }
    if (corner - toe).x <= zone {
        return Err(GrooveRefusal::NoGrooveUnderFillet.into());
    }
    let (left, right) = (Vec2::new(corner.x - fillet.stem, corner.y), Vec2::new(corner.x, corner.y + fillet.through));
    if !under(corner.y, right.y)? {
        return Err(GrooveRefusal::LegPastFace { part: parts[1] }.into());
    }
    // (an elbow's skin bends off the leg: not looked at there)
    let straight = !matches!(face_surface(picks[0].part, picks[0].outer), Some(FaceSurface::Torus { .. }));
    if straight
        && left.x + tol < toe.x - tol
        && !whole(picks[0].part, Vec2::new(left.x + tol, corner.y - MARK_HEIGHT), Vec2::new(toe.x - tol, corner.y - tol))?
    {
        return Err(GrooveRefusal::LegPastFace { part: parts[0] }.into());
    }
    Ok(wedge_fill(stem, [left, corner, right], root, &FillOptions { depth: None, ..*options }, tol)?)
}

/// The longer of two walls ended level with the other's root, where it is a solid end's that runs to
/// the axis beside a pipe's, or runs on past the other's root by more than a weld bridges
/// ([`butt_gap_past`]): the weld is as deep as the pipe's wall, its bore left open (B46-4, a cap on a
/// pipe). A wall a little thicker keeps the slope down to its own root.
/// shortcut: a wall whose arc crosses that level is left as it is; upgrade when a J is cut that deep.
fn end_at_the_pipe_s_root(walls: &mut [Vec<Seg2>; 2], tol: f64) {
    let span = |w: &[Seg2]| Some((ends(w.first()?).0, ends(w.last()?).1));
    let [Some((toe_a, root_a)), Some((toe_b, root_b))] = [span(&walls[0]), span(&walls[1])] else { return };
    let (long, root, level) = if root_a.y < root_b.y { (0, root_a.y, root_b.y) } else { (1, root_b.y, root_a.y) };
    let solid = root.abs() <= tol && level.abs() > tol;
    let thinner = (toe_a - root_a).y.min((toe_b - root_b).y);
    if !solid && near(root_a, root_b, butt_gap_past(thinner)) {
        return;
    }
    let wall = &mut walls[long];
    let Some(k) = wall.iter().position(|s| ends(s).1.y <= level + tol) else { return };
    let Some(Seg2::Line { a, b }) = wall.get(k).copied() else { return };
    // (a wall from its toe down past the level: `a` stands above it)
    let end = if b.y >= level - tol { b } else { cad_geom::section_points::line_down_at(a, b, level) };
    wall.truncate(k);
    if !near(a, end, tol) || wall.is_empty() {
        wall.push(Seg2::Line { a, b: end });
    }
}

/// The groove faces of `pick`, a ring held in pieces side by side as its first piece alone.
fn whole_rings(pick: &GroovePick<'_>) -> Result<Vec<usize>> {
    let (mut kept, mut taken): (Vec<usize>, Vec<usize>) = (Vec::new(), Vec::new());
    for &face in pick.faces {
        if !taken.contains(&face) {
            kept.push(face);
            taken.extend(ring_of(pick.part, face)?);
        }
    }
    Ok(kept)
}

/// `face` and the faces of `body` that carry its surface on round the axis, joined to it along edges
/// that are no arcs: a bevel cut on a domed cap's rim is two cones side by side (B46-12).
/// shortcut: pieces joined along straight lines (cones, cylinders, flat rings); a J's round wall in
/// pieces is joined along arcs, upgrade when a kernel makes one.
fn ring_of(body: &Body, face: usize) -> Result<Vec<usize>> {
    let mut ring = vec![face];
    let Some(surface) = face_surface(body, face) else { return Ok(ring) };
    let topology = body.topology();
    let tol = zone_tolerance()? * ALLOWANCE;
    let mut at = 0;
    while let Some(&f) = ring.get(at) {
        at += 1;
        for e in body.rim_edges(&[f])? {
            if edge_circle(body, e).is_some() {
                continue;
            }
            for g in topology.edge_face_pair(e).into_iter().flatten().map(|g| g as usize) {
                if ring.contains(&g) {
                    continue;
                }
                let Some(beside) = face_surface(body, g) else { continue };
                if same_surface(&surface, &beside, tol, &body.exact_bounds()?) {
                    ring.push(g);
                }
            }
        }
    }
    Ok(ring)
}

/// Where a toe `edges` that is no circle about the axis lies in the section (along the axis through
/// `origin` along `x`, and its distance from it): the middle between its nearest and its farthest
/// point from the axis, where they are within [`DRIFT`] of each other, the most a groove's face
/// may drift and still be built with one section; and how far from it the two are. `None` past it.
fn strayed_toe(body: &Body, edges: &[usize], origin: [f64; 3], [x, y, z]: [[f64; 3]; 3]) -> Option<(Vec2, f64)> {
    let all = body.edge_faces_and_points();
    let points = edges.iter().filter_map(|&e| all.get(e)).flat_map(|(_, points)| points);
    let at = points.map(|p| {
        let [along, a, b] = [x, y, z].map(|d| affine::distance_along(origin, d, [p.x, p.y, p.z]));
        Vec2::new(along, (a * a + b * b).sqrt())
    });
    let (low, high) = at.fold(None, |ends: Option<(Vec2, Vec2)>, p| {
        let (low, high) = ends.unwrap_or((p, p));
        Some((if p.y < low.y { p } else { low }, if p.y > high.y { p } else { high }))
    })?;
    let o = [0.0; 3];
    let across = affine::parallelogram_point([high.x, high.y, 0.0], [low.x, low.y, 0.0], o, -1.0, 0.0);
    let off = affine::distance_along(o, across, across).sqrt() / 2.0;
    near(low, high, DRIFT).then(|| ((low + high) / 2.0, off))
}

/// What is told of `weld`, one section all round between the two `picks`, beside a part whose edge is no circle about its axis
/// ([`strayed_toe`]): how far it lies off that edge. None within the accuracy of a built bead.
///
/// # Errors
/// As [`revolved_groove_weld`]'s of the picks.
pub(crate) fn strays(weld: &RevolvedFill, picks: [&GroovePick<'_>; 2]) -> Result<Vec<WeldNote>> {
    let (picks, parts, through) = stem_first(picks)?;
    let o = [0.0; 3];
    let [origin, x, y] = [weld.section.origin, weld.section.x, weld.section.y].map(|v| [v.x, v.y, v.z]);
    let axis = affine::parallelogram_point(o, x, y, weld.turn.x, weld.turn.y);
    let radial = affine::parallelogram_point(o, x, y, -weld.turn.y, weld.turn.x);
    let [normal, _] = affine::frame_axes(radial, axis)?;
    let axes = [axis, radial, normal];
    let mut told = Vec::new();
    for (pick, part) in picks.into_iter().zip(parts).take(if through { 1 } else { 2 }) {
        let chain = chain(&GroovePick { faces: &whole_rings(pick)?, ..*pick }, part)?;
        if chain.toe().first().is_none_or(|&e| ring(pick.part, e, origin, axes, weld.zone * ALLOWANCE).is_some()) {
            continue;
        }
        let off = strayed_toe(pick.part, chain.toe(), origin, axes).map(|(_, off)| off);
        if let Some(off) = off.filter(|off| *off > crate::weld_tolerance::ACCURACY) {
            let text = format!(
                "the {part:?} part's edge is no circle round the joint, and the weld has one section all round: up to {off:.2} mm off that edge"
            );
            told.push(WeldNote { text, warning: false });
        }
    }
    Ok(told)
}

/// A point of the first toe edge of `pick` (its middle: on the toe's circle).
fn toe(pick: &GroovePick<'_>, toe: &[usize]) -> Result<[f64; 3]> {
    let Some(&edge) = toe.first() else {
        return Err(GrooveRefusal::Invalid("a chain with no toe edge").into());
    };
    match solidcraft_kernel::edge_middle(pick.part, edge)? {
        Some(p) => Ok([p.x, p.y, p.z]),
        None => Err(GrooveRefusal::Invalid("an edge whose middle the kernel cannot find").into()),
    }
}

/// Edge `edge` of `body` as an arc (or a whole circle) about the axis through `origin` along `x`
/// (`y` and `z` square to it and each other, the section's radial and normal), within `tol`: where
/// its centre stands along the axis and its radius, and the angle it turns. `None` for any other
/// edge.
pub(crate) fn ring(body: &Body, edge: usize, origin: [f64; 3], [x, y, z]: [[f64; 3]; 3], tol: f64) -> Option<(Vec2, f64)> {
    let circle = edge_circle(body, edge)?;
    let (centre, normal) = ([circle.center.x, circle.center.y, circle.center.z], [circle.axis.x, circle.axis.y, circle.axis.z]);
    let on_axis = [y, z].into_iter().all(|d| affine::distance_along(origin, d, centre).abs() <= tol);
    let square = [y, z].into_iter().all(|d| affine::distance_along([0.0; 3], d, normal).abs() * circle.radius <= tol);
    (on_axis && square).then(|| (Vec2::new(affine::distance_along(origin, x, centre), circle.radius), circle.angle))
}

/// A part's wall in the section plane, from its toe `toe` away from the face: each groove face's
/// one line or arc on the toe's side of the axis (`y` past `tol`), each starting where the one
/// before ends (within `tol`). A straight face whose section there is not read (its edge held as two
/// surfaces' meeting, a piece of a ring that plane misses, a toe that strays) is the line between the
/// two circles round it, given with the faces.
fn wall_of(
    pick: &GroovePick<'_>,
    (faces, circles): (&[usize], &[Vec<Vec2>]),
    part: JointPart,
    section: &Plane,
    toe: Vec2,
    at: &impl Fn([f64; 3]) -> Vec2,
    tol: f64,
) -> Result<Vec<Seg2>> {
    let mut wall = Vec::with_capacity(faces.len());
    let mut from = toe;
    for (&face, circles) in faces.iter().zip(circles) {
        let pieces = revolved_face_section(pick.part, face, section)?.unwrap_or_default();
        // (a solid bar's end is one line across the axis: its half on the toe's side, down to the
        // axis, so the weld fills to the centre, BR12)
        let ours: Vec<Seg2> = pieces
            .iter()
            .filter_map(|p| seg(p, at))
            .map(|s| match s {
                Seg2::Line { a, b } if (a.y < -tol && b.y > tol) || (b.y < -tol && a.y > tol) => {
                    let on_axis = cad_geom::section_points::line_down_at(a, b, 0.0);
                    if a.y < 0.0 { Seg2::Line { a: on_axis, b } } else { Seg2::Line { a, b: on_axis } }
                }
                s => s,
            })
            .filter(|s| {
                let (a, b) = ends(s);
                a.y > -tol && b.y > -tol && a.y.max(b.y) > tol
            })
            .collect();
        let read = match ours.as_slice() {
            [s] if near(ends(s).0, from, tol) => Some(*s),
            [s] if near(ends(s).1, from, tol) => Some(reversed(s)),
            _ => None,
        };
        let between = || {
            let straight =
                matches!(face_surface(pick.part, face), Some(FaceSurface::Plane { .. } | FaceSurface::Cone { .. } | FaceSurface::Cylinder { .. }));
            match *circles.as_slice() {
                [a, b] if straight && near(a, from, tol) => Some(Seg2::Line { a, b }),
                [a, b] if straight && near(b, from, tol) => Some(Seg2::Line { a: b, b: a }),
                _ => None,
            }
        };
        let Some(s) = read.or_else(between) else {
            return Err(RevolvedRefusal::NoSection { part, face });
        };
        from = ends(&s).1;
        wall.push(s);
    }
    Ok(wall)
}

/// An axial piece in the section plane (`at` places a point in it): a line, or an arc
/// counter-clockwise in the plane's own axes. `None` for a whole circle (a sphere's) and an arc
/// whose angles the kernel refuses.
pub(crate) fn seg(piece: &AxialPiece, at: &impl Fn([f64; 3]) -> Vec2) -> Option<Seg2> {
    match *piece {
        AxialPiece::Line { start, end } => Some(Seg2::Line { a: at(start), b: at(end) }),
        AxialPiece::Arc { centre, start, end } => {
            let (c, s, e) = (at(centre), at(start), at(end));
            let radius = cad_geom::vec_geom::Vec2Geom::length(s - c);
            let start = affine::counterclockwise_sweep(c, Vec2::new(c.x + 1.0, c.y), s)?;
            let sweep = affine::counterclockwise_sweep(c, s, e)?;
            Some(Seg2::Arc { center: c, radius, start, sweep })
        }
        AxialPiece::Circle { .. } => None,
    }
}

/// The same line or arc mirrored across the section's x axis (the joint's axis).
pub(crate) fn mirrored(s: &Seg2) -> Seg2 {
    let flip = |p: Vec2| Vec2::new(p.x, -p.y);
    match *s {
        Seg2::Line { a, b } => Seg2::Line { a: flip(a), b: flip(b) },
        Seg2::Arc { center, radius, start, sweep } => Seg2::Arc { center: flip(center), radius, start: -start, sweep: -sweep },
        other => other,
    }
}

/// The same line or arc with its axes swapped, each turned by its sign (`x` and `y`, ±1): the
/// point (a, b) to (`x` b, `y` a). `None` for an arc whose start the kernel cannot place.
fn swapped(s: &Seg2, x: f64, y: f64) -> Option<Seg2> {
    let swap = |p: Vec2| Vec2::new(x * p.y, y * p.x);
    match *s {
        Seg2::Line { a, b } => Some(Seg2::Line { a: swap(a), b: swap(b) }),
        Seg2::Arc { center, radius, sweep, .. } => {
            let c = swap(center);
            let start = affine::counterclockwise_sweep(c, Vec2::new(c.x + 1.0, c.y), swap(ends(s).0))?;
            // a swap turns the plane over, a sign flip each turns it back
            Some(Seg2::Arc { center: c, radius, start, sweep: -x * y * sweep })
        }
        other => Some(other),
    }
}

#[cfg(test)]
#[path = "weld_groove_revolved_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
