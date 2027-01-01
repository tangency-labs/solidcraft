//! Groove welds along a joint of lines and arcs in one plane (#18500, T49): two bent sheets butted
//! end to end, the joint running along one flange, round the bend and along the other (Q218 A).
//! One section all along, swept along the joint.
//!
//! The first pick's toe (where its groove faces meet its outer faces) is the joint: its edges in
//! order from one end to the other, each one line or one arc, all in one plane. Across each toe
//! edge the groove is read in the plane square to it: through the line, or through the arc's
//! axis. Each part's groove faces give their lines and arcs there in closed form
//! ([`revolved_face_section`]: a plane square to the cut, a cylinder, cone or torus turned about the
//! arc's axis), walked from the toe. Every toe edge must give the same section, read with its toe
//! at the origin, `x` across the joint from the first part to the second and `y` out of the
//! weld's face. That section is filled ([`fill_channel`]) and swept along the toe ([`sweep`],
//! exact along lines and arcs). Nothing writes to a part.
//!
//! A bent sheet's end standing on a plate's face (a curved T joint, Q218 B) is built the same
//! way: the sheet is the first pick (the stem), the plate the second, its face as its only groove
//! face (a T joint's through part, as [`crate::weld_groove::groove_weld`] takes it). Across each
//! toe edge the plate's face is a line, and the plate's wall runs along it from where the stem's
//! outer face meets it to the stem's root.
//!
//! | Rust                 | What it is                                            |
//! |----------------------|-------------------------------------------------------|
//! | [`bent_groove_weld`] | The weld along the joint                              |
//! | [`BentPick`]         | One part's side of the joint: groove and outer faces  |
//! | [`BentGrooveWeld`]   | What it gives                                         |
//! | [`BentRefusal`]      | Why a joint of lines and arcs is refused              |
//!
//! # Not covered
//!
//! A section that changes along the joint is refused here, naming the toe edge where it changes; on a flange
//! [`bent_groove_by_faces`] builds it (W25), round a bend nothing does. A toe that closes on itself (a box section's) is built by
//! [`hollow_groove_weld`] only, a round tube's by [`crate::weld_groove_revolved`]; a toe edge that is
//! no line or arc (a free curve, Q200) is built between flat plates with square ends only (`free_curve`).
//! A J or U face on a flange (a cylinder
//! along the line) gives no section here, but does to [`bent_groove_by_faces`]. A curved T joint takes the stem first (the plate first
//! is refused); a stem standing off its plate is refused, as a straight T joint's is. The plate's
//! face is read in the cuts only: a hole or notch in it between them is not seen.

use std::collections::BTreeMap;

use cad_geom::beside_arc::turns_beside;
use cad_geom::path::rotate_about;
use cad_geom::space_points::within as near3;
use cad_values::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel::{
    Body, ChannelFill, FillOptions, KernelError, PathSeg, affine, edge_circle, edge_middle, edge_path, fill_channel, revolved_face_section, sweep,
};

use crate::weld_groove::{
    ALLOWANCE, GroovePick, GrooveRefusal, JointPart, MARK_HEIGHT, Seam, WeldNote, apart, ends, lowest, near, reversed, same_walls, stem_at_gap,
    walls_at_gap, weld_note, zone_tolerance,
};
use crate::weld_groove_revolved::seg;
use crate::weld_inspected::Prepared;

mod by_faces;
mod free_curve;

pub(crate) use by_faces::bent_groove_by_faces;
pub(crate) use free_curve::along_free_curve;

/// One part's side of a joint of lines and arcs.
#[derive(Debug, Clone, Copy)]
pub struct BentPick<'a> {
    /// The part (only read); the faces below are its record face indices.
    pub part: &'a Body,
    /// Its groove faces (bevels, lands, square ends), in any order. A T joint's through part
    /// (the second pick only): its one outer face, the same as `outer`.
    pub faces: &'a [usize],
    /// Its faces on the side the weld is made from, along the whole joint (a flange's face, the
    /// bend's, the other flange's), in any order. A T joint's through part: the plane the stem
    /// stands on.
    pub outer: &'a [usize],
}

/// Why a groove along lines and arcs is refused.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum BentRefusal {
    /// As for a straight joint: the picks ([`GrooveRefusal::Invalid`], [`GrooveRefusal::TJoint`],
    /// [`GrooveRefusal::ArrowFaceNotAtToe`], [`GrooveRefusal::PicksNotOneChain`] for a groove face
    /// in no wall, [`GrooveRefusal::OuterFaceNotPlane`] for a line of the toe on a curved face or
    /// a through part's face that is no plane), a curved T joint's stem off its plate
    /// ([`GrooveRefusal::StemOffThroughPart`], [`GrooveRefusal::GrooveFaceInterrupted`] in a cut), the fill
    /// ([`GrooveRefusal::Fill`], with the size that builds) and the kernel's calls.
    #[error(transparent)]
    Groove(#[from] GrooveRefusal),
    /// The first part's toe edges do not run one after another from one end to the other: they
    /// branch, or fall apart into runs.
    #[error("{}: its edge along the groove does not run as one line from one end to the other", JointPart::Left)]
    ToeNotOneRun,
    /// The first part's toe closes on itself (a tube's end): not built here.
    #[error("{}: its edge along the groove closes on itself: a joint all the way round is not built here yet", JointPart::Left)]
    ToeClosed,
    /// Toe edge `edge` of the first part is not one line or one arc (a free curve): not built yet
    /// (Q200).
    #[error("{}: its edge along the groove is not made of lines and arcs alone: not built yet", JointPart::Left)]
    ToeNotLineOrArc { edge: usize },
    /// Toe edge `edge` of the first part leaves the plane square to the joint that the toe starts
    /// in, by more than the tolerance.
    #[error("{}: its edge along the groove leaves the plane the joint starts in", JointPart::Left)]
    ToeNotFlat { edge: usize },
    /// A part's groove gives no section across the first part's toe edge `edge`: no groove face
    /// of it is square to the cut there or turned about the bend (a J face on a flange, an edge
    /// held as the intersection of two surfaces), its faces do not meet one after another from
    /// its toe, or the part does not run alongside the other there, or stops short of the edge's
    /// end.
    #[error("{part}: its groove could not be read on one stretch of the joint")]
    NoSection { part: JointPart, edge: usize },
    /// The section across the first part's toe edge `edge` is not the one across its first toe
    /// edge, or changes along the edge: not built yet (Q217).
    #[error("the groove's section changes along this bent joint: that is not built yet")]
    SectionChanges { edge: usize },
}

impl From<KernelError> for BentRefusal {
    fn from(e: KernelError) -> Self {
        Self::Groove(GrooveRefusal::Kernel(e))
    }
}

impl From<affine::AffineRefused> for BentRefusal {
    fn from(e: affine::AffineRefused) -> Self {
        Self::Groove(GrooveRefusal::Placement(e))
    }
}

type Result<T> = std::result::Result<T, BentRefusal>;

/// A groove weld along lines and arcs: its body and what built it.
#[derive(Debug)]
pub struct BentGrooveWeld {
    /// The weld's body: the fill swept along the joint.
    pub body: Body,
    /// The plane the section lies in where the sweep starts: its origin on the first part's toe,
    /// its `x` across the joint from the first part to the second, its `y` out of the weld's face.
    pub section: Plane,
    /// The joint the fill is swept along: the first part's toe, from `section`'s origin.
    pub path: Vec<PathSeg>,
    /// The section's fill: its region in `section`, its depths and notes (in the kernel's words;
    /// [`BentGrooveWeld::notes`] says them in weld words).
    pub fill: ChannelFill,
    /// The groove as it is cut in the parts (W70).
    pub(crate) prepared: Option<Prepared>,
    /// The zone tolerance it was built with.
    zone: f64,
    /// Its notes that are not the fill's: where a rolled plate ends before the other, toes with less room than asked.
    own: Vec<WeldNote>,
}

impl BentGrooveWeld {
    /// The fill's notes in weld words, as [`crate::weld_groove::GrooveWeld::notes`] says them.
    #[must_use]
    pub fn notes(&self) -> Vec<WeldNote> {
        self.fill.notes.iter().map(|note| weld_note(note, self.zone)).chain(self.own.clone()).collect()
    }
}

/// One edge of the first part's toe: the edge, its line or arc (in order along the toe) and the
/// outer face it bounds.
struct Toe {
    edge: usize,
    seg: PathSeg,
    outer: usize,
}

/// The section across one toe edge: both walls from their toes, and which groove faces gave them.
struct Station {
    walls: [Vec<Seg2>; 2],
    faces: [Vec<usize>; 2],
    /// Whether each part's last groove face lies in the cut in pieces: round a bore.
    hollow: [bool; 2],
}

/// The weld that fills the groove between the two picks all along a joint of lines and arcs, as
/// `options` asks.
///
/// The joint is the first pick's toe: the edges its groove faces share with its outer faces, one
/// after another from one end to the other (by their vertices), each one line or one arc
/// ([`edge_path`], [`edge_circle`]), all within the tolerance of the plane square to the joint
/// through its start. Across each toe edge, twice the tolerance in from each end and in its
/// middle, the section is read in the plane square to the edge: its origin on the toe, `x` across the joint (square
/// to the plane of the toe, from the first part to the second), `y` along the outer face's
/// outward normal at the toe (on the bend's face too, whichever side of the bend is welded). Each part's groove faces give their
/// lines and arcs there ([`revolved_face_section`]): a plane only where it is square to the cut
/// (it runs along the line, or across the arc's axis), a cylinder, cone or torus only where the
/// cut holds its axis, so the faces read across an arc are proved turned about it. Each wall is
/// walked from its toe (the first part's at the origin, the second's where its groove meets its
/// outer faces first across the joint), each next line or arc starting where the one before ends.
/// Every reading must give the same section; it is filled ([`fill_channel`]) and swept along
/// the toe ([`sweep`]). The depth is measured along `y` where the second part's toe is level with
/// the first's, else from the chord between the toes. Every groove face must give a wall
/// somewhere, and every wall must reach both ends of each toe edge (its ends, placed in the
/// cuts at the edge's ends, lie on their faces).
///
/// A second pick whose one groove face is its one outer face is a T joint's through part: `x`
/// then runs into its face, which must be a plane square to every cut, and its wall runs along
/// that face's line from where the line through the first part's toe along `x` meets it to the
/// first part's root, which must lie on it. The face must be whole between the two in every cut;
/// a hole or notch in it between the cuts is not seen, as for every face here.
///
/// # Errors
/// [`GrooveRefusal::Invalid`] for no groove or outer face, or one past the part's faces, or a
/// through part as the first pick; [`GrooveRefusal::TJoint`] for an outer face among the groove
/// faces but a through part's; [`GrooveRefusal::StemOffThroughPart`] for a root off the through
/// part's face, or the line along `x` meeting it nowhere; [`GrooveRefusal::GrooveFaceInterrupted`]
/// for a through part's face not whole under the wall in a cut;
/// [`GrooveRefusal::ArrowFaceNotAtToe`] for an outer face that meets no groove face;
/// [`BentRefusal::ToeNotOneRun`], [`BentRefusal::ToeClosed`], [`BentRefusal::ToeNotLineOrArc`],
/// [`BentRefusal::ToeNotFlat`]; [`GrooveRefusal::OuterFaceNotPlane`] for a line of the toe on a
/// curved outer face; [`BentRefusal::NoSection`]; [`BentRefusal::SectionChanges`];
/// [`GrooveRefusal::PicksNotOneChain`] for a groove face in no wall; [`GrooveRefusal::Fill`] with
/// the size that builds. The errors of the kernel calls otherwise.
pub fn bent_groove_weld(picks: [&BentPick<'_>; 2], options: &FillOptions) -> Result<BentGrooveWeld> {
    bent_groove_weld_as_asked(picks, options, None, None, false)
}

/// [`bent_groove_weld`] at the root gap `gap` asked, wherever the parts stand (the walls set apart evenly, as between flat
/// plates, on a T the stem's alone: the bead may lie in the parts), and on a backing `strip` with its face `face`, filled from the strip up.
/// `level`: one side of a groove cut from both faces, closed level at its root ([`crate::weld_groove::level_ends`]).
///
/// # Errors
/// As [`bent_groove_weld`]'s; [`GrooveRefusal::Invalid`] for a strip under a T joint or a second face on a strip;
/// [`GrooveRefusal::BackingNotUnderRoot`] where the strip does not lie against the root, all along and right across it.
pub(crate) fn bent_groove_weld_as_asked(
    picks: [&BentPick<'_>; 2],
    options: &FillOptions,
    gap: Option<f64>,
    strip: Option<(&Body, usize)>,
    level: bool,
) -> Result<BentGrooveWeld> {
    if strip.is_some() && through(picks[1]) {
        return Err(GrooveRefusal::Invalid("a backing strip under a bent sheet that stands on a plate").into());
    }
    if strip.is_some() && options.second_face.is_some() {
        return Err(GrooveRefusal::Invalid("a groove on a backing strip is filled from the strip up: no second face").into());
    }
    let mut read = toe_section(picks, false)?;
    if let Some(gap) = gap {
        read.walls = opened(picks, &read, gap)?;
    } else if strip.is_none() {
        free_curve::shut_at_root(&mut read);
    }
    if level {
        crate::weld_groove::level_ends(&mut read.walls, read.tol);
    }
    if let Some((strip, face)) = strip
        && !on_strip(picks[0], &read, strip)?
    {
        return Err(GrooveRefusal::BackingNotUnderRoot { face }.into());
    }
    let (fill, told) = filled_over(picks, &read, options)?;
    let (body, section, path) = swept_along(picks[0], &read, &fill.region)?;
    let own = read.told.iter().cloned().chain(told).collect();
    Ok(BentGrooveWeld { prepared: read.prepared(through(picks[1])), body, section, path, fill, zone: read.zone, own })
}

/// Sets the walls of `read` so far apart, each as far, that they stand `gap` apart at the root.
fn open_to(read: &mut ToeSection, gap: f64) {
    if let (Some(l), Some(r)) = (read.walls[0].last(), read.walls[1].last()) {
        let half = (gap - (ends(r).1 - ends(l).1).x) / 2.0;
        let by = |wall: &[Seg2], x: f64| crate::weld_float::moved(wall, Vec2::new(x, 0.0));
        read.walls = [by(&read.walls[0], -half), by(&read.walls[1], half)];
    }
}

/// The walls of `read` at the root gap `gap` asked, as between flat plates and on a flat T ([`walls_at_gap`]): root faces that
/// touch are the gap's sides too, and on a T the stem's wall moves alone.
fn opened(picks: [&BentPick<'_>; 2], read: &ToeSection, gap: f64) -> Result<[Vec<Seg2>; 2]> {
    let [left, right] = picks;
    let (Some(t), Some(toe)) = (read.toe.first(), read.walls[1].first().map(|s| ends(s).0)) else { return Ok(read.walls.clone()) };
    let (p, up, across) = cut_at(left, read, t, 0.5)?;
    let at = |x: f64, y: f64| affine::parallelogram_point(p, across, up, x, y);
    let lies = |face: usize, p: [f64; 3]| -> Result<bool> {
        let near = right.part.closest_to_point(&[face], &[], p)?;
        Ok(near.is_some_and(|c| c.distance <= read.tol))
    };
    // (the second part's own flange or bend there, 1 mm in from its toe)
    let mut outer = right.outer[0];
    for &face in right.outer {
        if lies(face, at(toe.x + 1.0, toe.y))? {
            outer = face;
        }
    }
    let parts = [GroovePick { part: left.part, faces: left.faces, outer: t.outer }, GroovePick { part: right.part, faces: right.faces, outer }];
    let frame = Plane { origin: v3(p), x: v3(across), y: v3(up) };
    let stands = through(right);
    let walls = walls_at_gap([&parts[0], &parts[1]], &frame, &read.walls, (gap, stands, f64::NEG_INFINITY), read.zone)?;
    // (a plate that ends under the stem's root face: the bead stops at the groove's root)
    if stands
        && let Some(end) = walls[1].last().map(|s| ends(s).1)
        && !lies(outer, at(end.x, end.y))?
    {
        return Ok(stem_at_gap(read.walls.clone(), gap, read.tol));
    }
    Ok(walls)
}

/// The cut of `read` across its toe edge `t`, a fraction `f` along it: its origin on the toe, the way out of the weld's face,
/// and the way across the joint. (A free curve lies in the plates' face, any other toe in one plane square to `across`.)
fn cut_at(left: &BentPick<'_>, read: &ToeSection, t: &Toe, f: f64) -> Result<([f64; 3], [f64; 3], [f64; 3])> {
    if read.smooth {
        let (p, d) = t.seg.along(f).ok_or(GrooveRefusal::Invalid("a toe edge that does not evaluate"))?;
        let up = outer_normal(left, t.outer)?;
        let [across, _] = affine::frame_axes(arr(d), up)?;
        return Ok((arr(p), up, across));
    }
    let (p, up) = cut_frame(left, t, f, read.across)?;
    Ok((p, up, read.across))
}

/// The most toe edges [`on_strip`] looks at.
const STRIP_PLACES: usize = 16;

/// Whether `strip` lies against the root of `read`, under it: both walls' lowest places and the middle between them, near
/// the ends and in the middle of its toe edges.
fn on_strip(left: &BentPick<'_>, read: &ToeSection, strip: &Body) -> Result<bool> {
    let (Some(l), Some(r)) = (read.walls[0].last().map(|s| ends(s).1), read.walls[1].last().map(|s| ends(s).1)) else { return Ok(false) };
    if (l - r).y.abs() > crate::weld_build::TOUCH {
        return Ok(false);
    }
    let (mut root, mut over) = (Vec::new(), Vec::new());
    let every = read.toe.len().div_ceil(STRIP_PLACES).max(1);
    for t in read.toe.iter().step_by(every).chain(read.toe.last()) {
        for f in [0.02, 0.5, 0.98] {
            let (p, up, across) = cut_at(left, read, t, f)?;
            let at = |x: f64, y: f64| v3(affine::parallelogram_point(p, across, up, x, y));
            root.extend([l.x, f64::midpoint(l.x, r.x), r.x].map(|x| at(x, l.y)));
            over.push(at(f64::midpoint(l.x, r.x), l.y + 2.0 * crate::weld_build::TOUCH));
        }
    }
    Ok(strip.nearest_distances(&root).iter().all(|d| *d <= crate::weld_build::TOUCH) && !over.into_iter().any(|p| strip.contains(p)))
}

/// The seam where the ends of a joint of lines and arcs touch with no groove between them (B39-4).
pub(crate) struct BentSeam<'p, 'a> {
    left: &'p BentPick<'a>,
    read: ToeSection,
    /// The seam on the weld's face and under the root, in the section's own plane.
    pub(crate) seams: [Seam; 2],
    /// Where the seam starts on the weld's face, and the way across it from the first part.
    pub(crate) from: [f64; 3],
    pub(crate) across: [f64; 3],
}

impl<'p, 'a> BentSeam<'p, 'a> {
    /// `None` for ends that stand apart, are prepared, or a T joint.
    ///
    /// # Errors
    /// As [`bent_groove_weld`]'s before it fills.
    pub(crate) fn read(picks: [&'p BentPick<'a>; 2]) -> Result<Option<Self>> {
        let read = toe_section(picks, false)?;
        let [left, right] = &read.walls;
        let touching = !through(picks[1]) && apart(left, right, read.tol).is_some_and(|g| g <= read.zone);
        let (true, Some(first), Some(last), Some(start)) = (touching, left.first(), left.last(), read.toe.first()) else {
            return Ok(None);
        };
        let (toe, root) = (ends(first).0, ends(last).1);
        let seam = |at: Vec2, up: f64| Seam { at, normal: Vec2::new(0.0, up), thickness: (toe - root).y, step: 0.0 };
        let (seams, from, across) = ([seam(toe, 1.0), seam(root, -1.0)], start.seg.end().into(), read.across);
        Ok(Some(Self { left: picks[0], seams, from, across, read }))
    }

    /// What the user is told of where it runs ([`alongside`]).
    pub(crate) fn told(&self) -> Option<&WeldNote> {
        self.read.told.as_ref()
    }

    /// `region` of the section swept along the seam.
    ///
    /// # Errors
    /// The errors of the kernel calls: a bend tighter than the region is high.
    pub(crate) fn swept(&self, region: &Region2) -> Result<Body> {
        swept_along(self.left, &self.read, region).map(|(body, ..)| body)
    }
}

/// Whether the groove between `walls` is cut from the weld's side only (a V, bevel, U or J): from the toes
/// in they come together and never part again. A square gap stays as wide, an X opens again.
fn cut_one_way([left, right]: &[Vec<Seg2>; 2], tol: f64) -> bool {
    let nearer = |wall: &[Seg2], way: f64| -> Vec<f64> {
        let steps = wall.iter().map(ends);
        steps.map(|(from, to)| way * (to - from).x).collect()
    };
    let steps = [nearer(left, 1.0), nearer(right, -1.0)].concat();
    steps.iter().all(|step| *step >= -tol) && steps.iter().any(|step| *step > tol)
}

/// Whether the ends butted at `picks` make a groove cut from the weld's side only ([`cut_one_way`]).
///
/// # Errors
/// As [`bent_groove_weld`]'s before it fills.
pub(crate) fn bent_one_way(picks: [&BentPick<'_>; 2]) -> Result<bool> {
    let read = toe_section(picks, false)?;
    Ok(!through(picks[1]) && cut_one_way(&read.walls, read.tol))
}

/// The flat backing run on the back of a groove cut from one side only (W97), swept round the bend as the
/// weld is: centred on the root, as wide as the thinner part's seam mark. `None` for any other groove;
/// `Some(None)` where the parts' backs are not level beside the root out to its edges, or it does not sweep.
///
/// # Errors
/// As [`bent_groove_weld`]'s before it fills; the errors of the kernel calls.
pub(crate) fn bent_back_run(picks: [&BentPick<'_>; 2]) -> Result<Option<Option<Body>>> {
    back_run_of(picks, &toe_section(picks, false)?)
}

/// [`bent_back_run`] along the toe of the section `read`.
fn back_run_of(picks: [&BentPick<'_>; 2], read: &ToeSection) -> Result<Option<Option<Body>>> {
    let [left, right] = &read.whole;
    let ([Some(lt), Some(rt)], [Some(lr), Some(rr)]) = ([left.first(), right.first()], [left.last(), right.last()]) else {
        return Ok(None);
    };
    if through(picks[1]) || !cut_one_way(&read.walls, read.tol) {
        return Ok(None);
    }
    let (l, r) = (ends(lr).1, ends(rr).1);
    if (l - r).y.abs() > read.tol {
        return Ok(Some(None));
    }
    let thickness = (ends(lt).0 - l).y.min((ends(rt).0 - r).y);
    let half = Seam { at: l, normal: Vec2::new(0.0, -1.0), thickness, step: 0.0 }.mark_width() / 2.0;
    let middle = ((l + r) / 2.0).x;
    let (lo, hi) = ((middle - half).min(l.x), (middle + half).max(r.x));
    let Some(region) = crate::weld_groove::run_section([lo, hi], l.y, None) else { return Ok(Some(None)) };
    let Ok((body, start, _)) = swept_along(picks[0], read, &region) else { return Ok(Some(None)) };
    // shortcut: the backs are read at the run's two edges where it starts; read them along the joint if a
    // back that changes comes up
    let level = picks.into_iter().zip([lo, hi]).all(|(pick, x)| {
        let on = cad_geom::space_points::placed(start.origin, [start.x, start.y], Vec2::new(x, l.y));
        pick.part.nearest_face(on).is_some_and(|(d, _)| d <= read.tol)
    });
    Ok(Some(level.then_some(body)))
}

/// The section across the toe of the joint of `picks`, the same all along it ([`bent_groove_weld`]);
/// `hollow`: across the walls of a hollow section's end ([`hollow_section`]).
fn toe_section(picks: [&BentPick<'_>; 2], hollow: bool) -> Result<ToeSection> {
    toe_section_on(picks, hollow, None)
}

/// [`toe_section`] on the toe edges `on` only, where given: groove faces beside other edges are then let be.
fn toe_section_on(picks: [&BentPick<'_>; 2], hollow: bool, on: Option<Vec<Toe>>) -> Result<ToeSection> {
    let parts = [JointPart::Left, JointPart::Right];
    if through(picks[0]) {
        return Err(GrooveRefusal::Invalid("a curved T joint takes the stem first and the through part second").into());
    }
    let through = through(picks[1]);
    for (pick, part) in picks.into_iter().zip(parts) {
        if !(through && part == JointPart::Right) {
            checked(pick, part)?;
        }
    }
    let zone = zone_tolerance()?;
    let tol = zone * ALLOWANCE;
    let [left, right] = picks;
    let whole_toe = on.is_none();
    if whole_toe
        && !hollow
        && !through
        && let Some(read) = free_curve::read(picks, zone, tol)?
    {
        return Ok(read);
    }
    let (toe, told) = match on {
        Some(on) => (on, None),
        None if hollow || through => (toe_run(left, tol, hollow)?, None),
        None => alongside(toe_run(left, tol, hollow)?, right, tol)?,
    };
    let Some(first) = toe.first() else {
        return Err(GrooveRefusal::Invalid("a toe with no edge").into());
    };
    // across the joint: square to the toe's plane, from the first part to the second
    let start = arr(first.seg.start());
    let across = match first.seg {
        PathSeg::Line { a, b } => affine::frame_axes(arr(b - a), outer_normal(left, first.outer)?)?[0],
        PathSeg::Arc { axis, .. } => affine::directed_unit(arr(axis)).ok_or(GrooveRefusal::Invalid("an arc with no axis"))?,
        _ => return Err(BentRefusal::ToeNotLineOrArc { edge: first.edge }),
    };
    let towards = if through {
        // into the through part's face
        let n = match right.part.face_plane_normal(right.outer[0])? {
            Some(n) => n.value,
            None => return Err(GrooveRefusal::OuterFaceNotPlane { part: JointPart::Right, face: right.outer[0] }.into()),
        };
        -affine::distance_along([0.0; 3], n, across)
    } else {
        let Some(&(right_toe, _)) = toe_edges(right, JointPart::Right)?.first() else {
            return Err(GrooveRefusal::Invalid("a toe with no edge").into());
        };
        let towards = affine::distance_along(start, across, middle(right.part, right_toe)?);
        // (toes that touch lie neither way: the way the second part's faces reach from there, W672)
        match right.part.face_boundary_ends(right.outer, across.into()).ok().flatten() {
            Some(ends) if towards <= tol => ends.into_iter().map(|p| affine::distance_along(start, across, arr(p))).sum::<f64>(),
            _ => towards,
        }
    };
    let across = if towards >= 0.0 { across } else { across.map(|c| -c) };
    // the toe in one plane square to `across`
    for t in &toe {
        let mid = t.seg.along(0.5).map(|(p, _)| arr(p));
        if [Some(arr(t.seg.start())), mid, Some(arr(t.seg.end()))]
            .into_iter()
            .any(|p| p.is_none_or(|p| affine::distance_along(start, across, p).abs() > tol))
        {
            return Err(BentRefusal::ToeNotFlat { edge: t.edge });
        }
    }
    // the section across each toe edge: the same everywhere, so both walls reach each toe edge's
    // ends within the zone.
    // shortcut: between those readings a face is taken to run whole (a hole or notch inside a
    // flange or the bend is not seen); a kernel check of each face's extent along its toe edge if
    // one comes up.
    let closed = toe.len() > 1 && toe.last().is_some_and(|t| near3(t.seg.end(), first.seg.start(), tol));
    let mut sections: Vec<Station> = Vec::with_capacity(toe.len());
    for (i, t) in toe.iter().enumerate() {
        let Some(length) = t.seg.length().filter(|&l| l > 4.0 * tol) else {
            return Err(BentRefusal::NoSection { part: JointPart::Left, edge: t.edge });
        };
        let read = |f: f64| {
            let section = station(picks, t, f, across, [through, hollow], tol)?;
            if hollow { on_plate(section, tol) } else { Ok(section) }
        };
        let mid = read(0.5)?;
        if hollow && !mid.hollow.contains(&true) {
            return Err(BentRefusal::NoSection { part: JointPart::Left, edge: t.edge });
        }
        let reference = sections.first().unwrap_or(&mid);
        let same = |s: &Station| same_walls(&s.walls, &reference.walls, tol);
        if !same(&mid) {
            return Err(BentRefusal::SectionChanges { edge: t.edge });
        }
        // at a tube's sharp corner the next wall stands in the cut: this one is read from where
        // that one's inner face meets it on (twice the wall's depth in at an open end, whose corner is not known)
        let depth = mid.walls.iter().flatten().flat_map(|s| <[Vec2; 2]>::from(ends(s))).map(|p| p.y.abs()).fold(0.0, f64::max);
        let corner = |one: Option<&Toe>, two: Option<&Toe>| {
            let ways = one.zip(two).and_then(|(p, q)| Some((p.seg.tangents()?.1, q.seg.tangents()?.0)));
            let turn = ways.map_or(2.0, |(u, v)| {
                let c = cad_geom::about_line::lean(u, v).clamp(-1.0, 1.0);
                ((1.0 - c) / (1.0 + c)).sqrt()
            });
            if hollow { turn * depth } else { 0.0 }
        };
        let before = if i > 0 { toe.get(i - 1) } else { toe.last().filter(|_| closed) };
        let after = toe.get(i + 1).or_else(|| toe.first().filter(|_| closed));
        let mut whole_at = Vec::with_capacity(2);
        for (at_end, inset) in [(false, corner(before, Some(t))), (true, corner(Some(t), after))] {
            if inset <= tol {
                whole_at.push(if at_end { 1.0 } else { 0.0 });
            }
            // (clear of that inner face: a cut that holds it reads the bore as part of the end face)
            let f = (inset + 2.0 * tol) / length;
            if f < 0.5 && !same(&read(if at_end { 1.0 - f } else { f })?) {
                return Err(BentRefusal::SectionChanges { edge: t.edge });
            }
        }
        reaches_ends(picks, t, &mid, across, &whole_at, tol)?;
        sections.push(mid);
    }
    // every groove face gives a wall somewhere, or a piece of its surface joined to it does (a cone parted where
    // it closes, W25)
    for section in &mut sections {
        for (pick, faces) in picks.into_iter().zip(&mut section.faces) {
            *faces = faces.iter().flat_map(|&f| crate::weld_surfacing::whole_face(pick.part, f)).collect();
        }
    }
    for ((pick, part), i) in picks.into_iter().zip(parts).zip(0..) {
        if let Some(&face) = pick.faces.iter().find(|f| whole_toe && !sections.iter().any(|s| s.faces[i].contains(f))) {
            return Err(GrooveRefusal::PicksNotOneChain { part, face }.into());
        }
    }
    let Some(section) = sections.into_iter().next() else {
        return Err(GrooveRefusal::Invalid("a toe with no edge").into());
    };
    let whole = section.walls.clone();
    let walls = if hollow {
        settled(section.walls, section.hollow, tol).ok_or(BentRefusal::NoSection { part: JointPart::Right, edge: first.edge })?
    } else {
        section.walls
    };
    Ok(ToeSection { walls, whole, toe, across, zone, tol, told, smooth: false })
}

/// `toe` over the turns the second part runs beside it, and what the user is told of that, where it is arcs round
/// one axis: rolled plates end to end, one of them reaching farther round, are welded up to where the other ends
/// (W25), as flat plates are (T208). Any other toe as it is.
/// shortcut: beside each other at both ends of the arc and not between, two seams, the toe stays whole and is
/// refused; lay a bead on each if such shells come up.
fn alongside(toe: Vec<Toe>, right: &BentPick<'_>, tol: f64) -> Result<(Vec<Toe>, Option<WeldNote>)> {
    if !toe.iter().all(|t| matches!(t.seg, PathSeg::Arc { .. })) {
        return Ok((toe, None));
    }
    let arc = |e: usize| {
        let c = edge_circle(right.part, e)?;
        Some(PathSeg::Arc { a: c.start, center: c.center, axis: c.axis.vec(), angle: c.angle })
    };
    let Some(other) = toe_edges(right, JointPart::Right)?.into_iter().map(|(e, _)| arc(e)).collect::<Option<Vec<_>>>() else {
        return Ok((toe, None));
    };
    let round: f64 = other.iter().map(|s| if let PathSeg::Arc { angle, .. } = s { *angle } else { 0.0 }).sum();
    let mut held: Vec<Toe> = Vec::new();
    // how far the second part reaches round, on the toe's own radius, and how much of the toe it runs beside
    let (mut reach, mut shared) = (0.0, 0.0);
    // whether the toe goes on from the last piece held
    let mut goes_on = true;
    for t in &toe {
        let PathSeg::Arc { a, center, axis, angle } = t.seg else { continue };
        let (Some(length), Some(turns)) = (t.seg.length(), turns_beside(&t.seg, &other, tol)) else { return Ok((toe, None)) };
        let radius = length / angle.abs();
        reach = round * radius;
        // (a hair at an end is no stretch to weld)
        let kept: Vec<[f64; 2]> = turns.into_iter().filter(|[from, to]| (to - from) * radius > 4.0 * tol).collect();
        let [from, to] = match kept[..] {
            [] => {
                goes_on = held.is_empty();
                continue;
            }
            [one] => one,
            _ => return Ok((toe, None)),
        };
        let (from, to) = (if from * radius <= tol { 0.0 } else { from }, if (angle - to) * radius <= tol { angle } else { to });
        if !goes_on || (from > 0.0 && !held.is_empty()) {
            return Ok((toe, None));
        }
        goes_on = to >= angle;
        shared += (to - from) * radius;
        let seg = PathSeg::Arc { a: rotate_about(a, center, axis, from), center, axis, angle: to - from };
        held.push(Toe { seg: if from > 0.0 || to < angle { seg } else { t.seg }, ..*t });
    }
    let whole: f64 = toe.iter().filter_map(|t| t.seg.length()).sum();
    if held.is_empty() || (whole - shared <= tol && reach - shared <= tol) {
        return Ok((toe, None));
    }
    let joint = whole + reach - shared;
    let text = format!("a part ends before the other along the joint: the weld stops there, {shared:.2} mm of the joint's {joint:.2} mm");
    Ok((held, Some(WeldNote { text, warning: false })))
}

/// Why a hollow section standing on a plate with no gap gets no butt weld.
pub(crate) const STANDS_SHUT: &str =
    "there is no groove to fill here: the parts meet with no gap. Weld the foot of a T joint with a fillet, or cut a groove (bevel, V, J)";

/// The section `read` across a hollow part's wall (the first), the second part's wall no higher and no deeper
/// than that one where it is the flat face of a plate the hollow part stands on: a cap flush with it, or a
/// plate that reaches past it by at least the wall's own thickness (less is a step, sloped over as between
/// plates). Read so in every cut, a hole in the plate clear of the wall changes nothing.
///
/// # Errors
/// [`GrooveRefusal::Invalid`] with [`STANDS_SHUT`] for a square end on such a plate with no gap.
fn on_plate(mut read: Station, tol: f64) -> Result<Station> {
    let reach = |wall: &[Seg2]| Some([ends(wall.first()?).0.y, ends(wall.last()?).1.y]);
    let (Some([top, low]), Some([plate_top, plate_low])) = (reach(&read.walls[0]), reach(&read.walls[1])) else { return Ok(read) };
    let stands = plate_top - top >= top - low;
    let capped = (plate_top - top).abs() <= tol && !read.hollow[1];
    if !(stands || capped) || plate_low > low + tol {
        return Ok(read);
    }
    let land = read.walls[1].iter().enumerate().find_map(|(i, s)| match *s {
        Seg2::Line { a, b } if a.y >= top - tol && b.y <= low + tol && (a - b).y > tol => Some((i, a, b)),
        _ => None,
    });
    let Some((i, a, b)) = land else { return Ok(read) };
    let at = |y: f64| {
        let y = y.clamp(b.y, a.y);
        cad_geom::section_points::line_at(a, b, y)
    };
    let (from, to) = (at(top), at(low));
    // (the first wall's toe is the cut's origin)
    if stands && from.x <= tol {
        return Err(GrooveRefusal::Invalid(STANDS_SHUT).into());
    }
    read.walls[1] = vec![Seg2::Line { a: from, b: to }];
    // (each wall's faces in its order: the land's first)
    read.faces[1].swap(0, i);
    Ok(read)
}

/// The walls of a hollow section's end as they are filled: a cap plate's face, whole across the bore,
/// ended level with the tube's wall, and root faces lying against each other left off,
/// as between plates. `None` where the two walls do not stand beside each other.
fn settled(mut walls: [Vec<Seg2>; 2], hollow: [bool; 2], tol: f64) -> Option<[Vec<Seg2>; 2]> {
    let [left, right] = &mut walls;
    let reach = |wall: &[Seg2]| Some([ends(wall.first()?).0.y, ends(wall.last()?).1.y]);
    let ([top, low], [other_top, other_low]) = (reach(left)?, reach(right)?);
    let root = low.max(other_low);
    for wall in [&mut *left, &mut *right].into_iter().filter(|_| hollow[0] != hollow[1]) {
        if let Some(Seg2::Line { a, b }) = wall.last_mut()
            && a.y - root > tol
            && root - b.y > tol
        {
            *b = cad_geom::section_points::line_share_at(*a, *b, root);
        }
    }
    if root > top.min(other_top) - tol {
        return None;
    }
    while left.len() > 1
        && right.len() > 1
        && let (Some(l), Some(r)) = (left.last(), right.last())
        && near(ends(l).0, ends(r).0, tol)
        && near(ends(l).1, ends(r).1, tol)
    {
        left.pop();
        right.pop();
    }
    Some(walls)
}

/// A joint of lines and arcs read across its toe ([`toe_section`]).
pub(crate) struct ToeSection {
    /// The two walls the groove is filled between, from their toes.
    pub(crate) walls: [Vec<Seg2>; 2],
    /// The same with the root faces that lie against each other.
    pub(crate) whole: [Vec<Seg2>; 2],
    toe: Vec<Toe>,
    /// The way across the joint where the toe starts, and all along one that lies in a plane square to it.
    across: [f64; 3],
    zone: f64,
    tol: f64,
    /// What the user is told of where the weld runs ([`alongside`]).
    told: Option<WeldNote>,
    /// Whether the toe is a free curve followed by many lines and arcs.
    smooth: bool,
}

impl ToeSection {
    /// The groove as it is cut in the parts (W70), its walls read down to their backs; `on_plate`: a T joint's, the second
    /// part its through part.
    pub(crate) fn prepared(&self, on_plate: bool) -> Option<Prepared> {
        Prepared::of_walls(&self.whole, [on_plate, !on_plate], self.tol)
    }

    /// The first toe edge, a record edge of the first part.
    pub(crate) fn edge(&self) -> usize {
        self.toe.first().map_or(0, |t| t.edge)
    }

    /// Where the toe starts and ends.
    pub(crate) fn run(&self) -> [[f64; 3]; 2] {
        let end = |t: Option<&Toe>, at_end: bool| t.map_or([0.0; 3], |t| arr(if at_end { t.seg.end() } else { t.seg.start() }));
        [end(self.toe.first(), false), end(self.toe.last(), true)]
    }
}

/// The groove across the walls of a hollow section's end: `picks` name the outer faces of one wall, of
/// several that meet, or of all, and the groove faces from them in to the bore. As [`bent_groove_weld`]
/// reads its joint, but the toe may turn sharp corners and close on itself.
///
/// # Errors
/// As [`bent_groove_weld`]'s before it fills; [`BentRefusal::NoSection`] where neither part is hollow in the
/// cut, or the two walls do not stand beside each other.
pub(crate) fn hollow_section(picks: [&BentPick<'_>; 2]) -> Result<ToeSection> {
    toe_section(picks, true)
}

/// A bead along walls of a hollow section's end ([`hollow_groove_weld`]).
pub(crate) struct HollowWeld {
    pub(crate) body: Body,
    /// The plane its section `region` lies in, where `path` starts.
    pub(crate) section: Plane,
    pub(crate) region: Region2,
    pub(crate) path: Vec<PathSeg>,
    pub(crate) notes: Vec<WeldNote>,
    /// The ends touch with no groove: the flat mark on their seam.
    pub(crate) mark: bool,
}

/// The weld between the ends of two hollow sections along the walls `picks` name ([`hollow_section`]),
/// mitred at sharp corners; `gap`: the root gap asked, as [`crate::weld_groove::groove_weld_to_part_end_at_gap`]
/// takes it.
///
/// # Errors
/// As [`hollow_section`]'s; [`GrooveRefusal::Fill`] with the size that builds; the errors of the kernel calls.
pub(crate) fn hollow_groove_weld(picks: [&BentPick<'_>; 2], options: &FillOptions, gap: Option<f64>) -> Result<HollowWeld> {
    let mut read = toe_section(picks, true)?;
    let gap = opened_on_plate(picks, &mut read, gap);
    if let Some(gap) = gap {
        open_to(&mut read, gap);
    }
    let mark = apart(&read.walls[0], &read.walls[1], read.tol).is_some_and(|g| g <= read.zone);
    let (region, notes) = if let (true, Some(first), Some(last)) = (mark, read.walls[0].first(), read.walls[0].last()) {
        let (toe, root) = (ends(first).0, ends(last).1);
        let seam = Seam { at: toe, normal: Vec2::new(0.0, 1.0), thickness: (toe - root).y, step: 0.0 };
        let half = seam.mark_width() / 2.0;
        let (lo, hi) = (toe.y, toe.y + MARK_HEIGHT);
        let corners = [(toe.x - half, lo), (toe.x + half, lo), (toe.x + half, hi), (toe.x - half, hi)].map(|(x, y)| Vec2::new(x, y));
        (Region2 { outer: Loop2::polygon(&corners), holes: Vec::new() }, Vec::new())
    } else {
        let (fill, told) = filled_over(picks, &read, options)?;
        (fill.region, fill.notes.iter().map(|note| weld_note(note, read.zone)).chain(told).collect())
    };
    let (body, section, path) = swept_along(picks[0], &read, &region)?;
    Ok(HollowWeld { body, section, region, path, notes, mark })
}

/// The groove `read` filled as `options` asks ([`fill_channel`]), a depth from the bottom up ([`lowest`]).
fn filled(read: &ToeSection, options: &FillOptions) -> Result<ChannelFill> {
    let [left_wall, right_wall] = &read.walls;
    // the depth along y where the second toe is level with the first
    let level = right_wall.first().is_some_and(|s| ends(s).0.y.abs() <= read.tol);
    let normal = level.then(|| Vec2::new(0.0, 1.0));
    let low = lowest([left_wall, right_wall], normal, options, read.tol);
    let ([left, right], options) = low.as_ref().map_or(([left_wall.as_slice(), right_wall.as_slice()], options), |low| (low.walls(), &low.options));
    match fill_channel(left, right, normal, options)? {
        Ok(mut fill) => {
            fill.notes.extend(low.and_then(|low| low.told));
            Ok(fill)
        }
        Err(refusal) => Err(GrooveRefusal::Fill { why: refusal.why, fit: refusal.fit }.into()),
    }
}

/// The root gap still to be asked of the fill of `read`, `gap` being asked: of a part on a plate that goes on past the groove
/// its own wall is set that far off the plate here, alone, as a T joint's stem is, so that the weld stays on the plate's face.
pub(crate) fn opened_on_plate(picks: [&BentPick<'_>; 2], read: &mut ToeSection, gap: Option<f64>) -> Option<f64> {
    use cad_geom::vec_geom::Vec2Geom as _;
    let [left, right] = &read.whole;
    let (Some(asked), Some(l), Some(r), Some(first)) = (gap, left.last(), right.last(), right.first()) else { return gap };
    let (toe, below) = ends(first);
    if goes_on(picks, read, toe, below, false).is_none() {
        return gap;
    }
    let by = ends(l).1.dist(ends(r).1) - asked;
    read.walls = [crate::weld_float::moved(left, Vec2::new(by, 0.0)), right.clone()];
    None
}

/// The way the second part's face goes on past the groove at its edge `toe`, from the point `inside` the groove: `None` where
/// it ends there, or runs on level with the first part's skin. `second`: under the root.
fn goes_on(picks: [&BentPick<'_>; 2], read: &ToeSection, toe: Vec2, inside: Vec2, second: bool) -> Option<Vec2> {
    use cad_geom::{blended_curve::turns_in, section_points::way_to};
    let way = way_to(inside, toe)?;
    if !(if second { turns_in(-way, -Vec2::X) } else { turns_in(Vec2::X, way) }) {
        return None;
    }
    let (p, y) = cut_frame(picks[0], read.toe.first()?, 0.5, read.across).ok()?;
    let past = toe + way * MARK_HEIGHT;
    let there = affine::parallelogram_point(p, read.across, y, past.x, past.y);
    let on = picks[1].part.closest_to_point(picks[1].faces, &[], there).ok()??;
    (on.distance <= read.tol).then_some(way)
}

/// A blended face asked where the second part's face goes on past the groove at an angle to the first one's skin: a plate that
/// a hollow section or a bent sheet stands on.
struct PlateCorner {
    /// Under the root.
    second: bool,
    /// The groove's edges there: the first part's, and the plate's.
    toes: [Vec2; 2],
    /// The way on along the plate.
    way: Vec2,
    height: f64,
    overlap: f64,
}

/// The faces `options` asks for that lie in such a corner; none for a depth that ends below the parts' skins.
fn corners_on_plate(picks: [&BentPick<'_>; 2], read: &ToeSection, options: &FillOptions) -> Vec<PlateCorner> {
    let [left, right] = &read.walls;
    let (Some(lf), Some(ll), Some(rf), Some(rl)) = (left.first(), left.last(), right.first(), right.last()) else { return Vec::new() };
    if lowest([left, right], Some(Vec2::new(0.0, 1.0)), options, read.tol).is_some() {
        return Vec::new();
    }
    let ((toe, below), (above, root)) = (ends(rf), ends(rl));
    let faces = [(Some(options.face), false, [ends(lf).0, toe], below), (options.second_face, true, [ends(ll).1, root], above)];
    let corner = |(face, second, toes, inside): (Option<solidcraft_kernel::Contour>, bool, [Vec2; 2], Vec2)| {
        let Some(solidcraft_kernel::Contour::ConvexBlended { height, overlap }) = face else { return None };
        // (a groove shut at its root has no face there)
        if overlap <= read.zone || near(toes[0], toes[1], read.zone) {
            return None;
        }
        Some(PlateCorner { second, toes, way: goes_on(picks, read, toes[1], inside, second)?, height, overlap })
    };
    faces.into_iter().filter_map(corner).collect()
}

/// Whether a blended face `options` asks for on the end of a hollow section is one curve from it round to a plate
/// ([`filled_over`]).
///
/// # Errors
/// As [`hollow_section`]'s.
pub(crate) fn curves_on_plate(picks: [&BentPick<'_>; 2], options: &FillOptions) -> Result<bool> {
    let blended = |face: Option<solidcraft_kernel::Contour>| matches!(face, Some(solidcraft_kernel::Contour::ConvexBlended { .. }));
    if !blended(Some(options.face)) && !blended(options.second_face) {
        return Ok(false);
    }
    Ok(!corners_on_plate(picks, &hollow_section(picks)?, options).is_empty())
}

/// Where a face ([`PlateCorner::curve`]) is laid: the groove's edges, how far out it reaches from each, and what is told of it.
type Laid = ([Vec2; 2], [Vec2; 2], Option<String>);

impl PlateCorner {
    /// The curve's ends, on the first part's skin and on the plate, each as far out as asked or as both have room for all along
    /// the joint: the parts are whole under it, and it is clear of the first part's other walls. `None` with no room.
    fn curve(&self, picks: [&BentPick<'_>; 2], read: &ToeSection) -> Option<Laid> {
        use crate::weld_build::{TOUCH, toe_runs};
        use cad_geom::vec_geom::Vec2Geom as _;
        use solidcraft_kernel::{BoolOp, boolean};
        let ([stem, plate], back) = (self.toes, -Vec2::X);
        let side = if self.second { -1.0 } else { 1.0 };
        // (a strip just under the part's skin, `run` long from the groove's edge `from`)
        let whole = |part: &Body, from: Vec2, way: Vec2, side: f64, run: f64| {
            let into = way.perp() * side;
            let at = |along: f64, deep: f64| from + way * along + into * deep;
            let (near, far) = (read.tol, run - read.tol);
            let mut corners = [at(near, near), at(far, near), at(far, MARK_HEIGHT), at(near, MARK_HEIGHT)];
            if side < 0.0 {
                corners.reverse();
            }
            let strip = Region2 { outer: Loop2::polygon(&corners), holes: Vec::new() };
            swept_along(picks[0], read, &strip).is_ok_and(|(strip, ..)| matches!(boolean(&strip, part, BoolOp::Cut), Ok(None)))
        };
        let up = toe_runs::longest(self.overlap, |run| whole(picks[0].part, stem, back, side, run))?;
        let middles: Vec<_> = read.toe.iter().filter_map(|t| cut_frame(picks[0], t, 0.5, read.across).ok()).collect();
        let clear = |foot: f64| {
            let over = stem + back * up + back.perp() * (-side * foot);
            let place = |&(p, y): &([f64; 3], [f64; 3])| v3(affine::parallelogram_point(p, read.across, y, over.x, over.y));
            let places: Vec<Vec3> = middles.iter().map(place).collect();
            picks[0].part.nearest_distances(&places).iter().all(|d| *d >= foot - TOUCH)
        };
        let foot = cad_geom::blended_curve::foot(self.height, self.overlap, stem.dist(plate));
        let out = toe_runs::longest(foot, |foot| clear(foot) && whole(picks[1].part, plate, self.way, -side, foot))?;
        let told = toe_runs::told(self.overlap, [Some(up), Some(out.min(self.overlap))]).and_then(|told| told.text());
        let (a, b) = (stem + back * up, plate + self.way * out);
        // (the face runs from the plate to the first part, the one under the root the other way)
        Some(if self.second { ([plate, stem], [b, a], told) } else { ([stem, plate], [a, b], told) })
    }
}

/// The groove `read` filled as `options` asks ([`filled`]), its blended faces beside a plate one curve from the first part
/// round to the plate, the same all along the sides and round the corners (H132), as on a straight T; plain toes where there is
/// no room for one. And what the user is told of them.
fn filled_over(picks: [&BentPick<'_>; 2], read: &ToeSection, options: &FillOptions) -> Result<(ChannelFill, Vec<WeldNote>)> {
    use solidcraft_kernel::{Contour, FillFailure, FillSide};
    let (mut under, mut laid, mut notes) = (*options, Vec::new(), Vec::new());
    for corner in corners_on_plate(picks, read, options) {
        let (face, told) = match corner.curve(picks, read) {
            Some((toes, out, told)) => {
                laid.push((toes, out, corner.second));
                (Contour::Flat, told)
            }
            None => (Contour::Convex { height: corner.height }, Some(crate::weld_build::TOES_PLAIN.to_owned())),
        };
        if corner.second {
            under.second_face = Some(face);
        } else {
            under.face = face;
        }
        notes.extend(told.map(|text| WeldNote { text, warning: false }));
    }
    let mut fill = filled(read, &under)?;
    for (toes, out, second) in laid {
        if crate::weld_build::toe_runs::laid_over(&mut fill.region, toes, out, read.tol).is_none() {
            let side = if second { FillSide::Second } else { FillSide::Face };
            return Err(GrooveRefusal::Fill { why: FillFailure::BlendedToesOffChord { side }, fit: None }.into());
        }
    }
    Ok((fill, notes))
}

/// `region`, in the cut of `read`, swept along its toe: the body, the plane it starts in and the path.
fn swept_along(left: &BentPick<'_>, read: &ToeSection, region: &Region2) -> Result<(Body, Plane, Vec<PathSeg>)> {
    // the sweep starts where `across` × y runs along the path; else from the toe's other end
    let mut path: Vec<(PathSeg, usize)> = read.toe.iter().map(|t| (t.seg, t.outer)).collect();
    // round sharp corners it starts half way along a side, not in a mitre
    if let (Some(&(first @ PathSeg::Line { a, b }, outer)), Some((last, _))) = (path.first(), path.last())
        && near3(last.end(), a, read.tol)
        && let (Some((from, _)), Some((_, into))) = (first.tangents(), last.tangents())
        && cad_geom::about_line::lean(from, into) < 1.0 - 1e-6
    {
        let middle = a + (b - a) * 0.5;
        path[0].0 = PathSeg::Line { a: middle, b };
        path.push((PathSeg::Line { a, b: middle }, outer));
    }
    let (plane, forward) = start_plane(left, path.first(), read.across, false)?;
    if !forward {
        path = path.into_iter().rev().map(|(s, o)| (s.reversed(), o)).collect();
    }
    let (plane, _) = if forward { (plane, true) } else { start_plane(left, path.first(), read.across, true)? };
    let path: Vec<PathSeg> = path.into_iter().map(|(s, _)| s).collect();
    let smooth = if read.smooth { crate::weld_float::swept_smooth(&plane, region, &path) } else { None };
    let body = match smooth {
        Some(body) => body,
        None => sweep(&plane, region, &path)?,
    };
    Ok((body, plane, path))
}

/// Whether `pick` is a T joint's through part: its one groove face is its one outer face, in range.
fn through(pick: &BentPick<'_>) -> bool {
    matches!((pick.faces, pick.outer), ([f], [o]) if f == o && *f < pick.part.topology().face_count())
}

/// The picks' faces checked: some groove and outer faces, all the part's, none both.
fn checked(pick: &BentPick<'_>, part: JointPart) -> Result<()> {
    if pick.faces.is_empty() || pick.outer.is_empty() {
        return Err(GrooveRefusal::Invalid("no groove or outer face picked").into());
    }
    let n = pick.part.topology().face_count();
    if pick.faces.iter().chain(pick.outer).any(|&f| f >= n) {
        return Err(GrooveRefusal::Invalid("a groove or outer face the part does not have").into());
    }
    if pick.outer.iter().any(|f| pick.faces.contains(f)) {
        return Err(GrooveRefusal::TJoint { part }.into());
    }
    Ok(())
}

/// Each toe edge of `pick` (an edge its groove faces share with an outer face) and the outer face
/// it bounds.
///
/// # Errors
/// [`GrooveRefusal::ArrowFaceNotAtToe`] for an outer face that meets no groove face.
fn toe_edges(pick: &BentPick<'_>, part: JointPart) -> Result<Vec<(usize, usize)>> {
    let groove = pick.part.rim_edges(pick.faces)?;
    let mut toe = Vec::new();
    for &outer in pick.outer {
        let here: Vec<usize> = pick.part.rim_edges(&[outer])?.into_iter().filter(|e| groove.contains(e)).collect();
        if here.is_empty() {
            return Err(GrooveRefusal::ArrowFaceNotAtToe { part, face: outer }.into());
        }
        toe.extend(here.into_iter().map(|e| (e, outer)));
    }
    Ok(toe)
}

/// The first part's toe edges in order from one end to the other (by their vertices, from the
/// end vertex of lowest index), each as its one line or arc ([`line_or_arc`]) running that way; with
/// `closes` also round a toe that comes back to where it starts.
fn toe_run(pick: &BentPick<'_>, tol: f64, closes: bool) -> Result<Vec<Toe>> {
    let edges = toe_edges(pick, JointPart::Left)?;
    let topology = pick.part.topology();
    let vertices = |e: usize| topology.edge_vertices(e).ok_or(GrooveRefusal::Invalid("an edge the kernel does not have"));
    let mut count: BTreeMap<u32, usize> = BTreeMap::new();
    for &(e, _) in &edges {
        let [a, b] = vertices(e)?;
        if a == b {
            return Err(BentRefusal::ToeClosed);
        }
        *count.entry(a).or_default() += 1;
        *count.entry(b).or_default() += 1;
    }
    if count.values().any(|&n| n > 2) {
        return Err(BentRefusal::ToeNotOneRun);
    }
    let lone: Vec<u32> = count.iter().filter(|&(_, &n)| n == 1).map(|(&v, _)| v).collect();
    let mut at = match lone.as_slice() {
        [] => *count.keys().next().filter(|_| closes && edges.len() > 2).ok_or(BentRefusal::ToeClosed)?,
        [first, _] => *first,
        _ => return Err(BentRefusal::ToeNotOneRun),
    };
    let mut run: Vec<Toe> = Vec::with_capacity(edges.len());
    while let Some(&(edge, outer)) = edges.iter().find(|&&(e, _)| !run.iter().any(|t| t.edge == e) && vertices(e).is_ok_and(|v| v.contains(&at))) {
        let [a, b] = vertices(edge)?;
        at = if a == at { b } else { a };
        run.push(Toe { edge, seg: line_or_arc(pick.part, edge)?, outer });
    }
    if run.len() != edges.len() {
        return Err(BentRefusal::ToeNotOneRun);
    }
    // each edge turned to start where the one before ends (the first to end where the next
    // starts), by their points: an edge's curve may run either way between its vertices
    let second = run.get(1).map(|t| [t.seg.start(), t.seg.end()]);
    if let (Some(first), Some(next)) = (run.first_mut(), second)
        && next.iter().any(|&p| near3(first.seg.start(), p, tol))
    {
        first.seg = first.seg.reversed();
    }
    let mut end: Option<Vec3> = None;
    for t in &mut run {
        if let Some(end) = end {
            if near3(t.seg.end(), end, tol) {
                t.seg = t.seg.reversed();
            }
            if !near3(t.seg.start(), end, tol) {
                return Err(BentRefusal::ToeNotOneRun);
            }
        }
        end = Some(t.seg.end());
    }
    Ok(run)
}

/// Edge `edge` of `part` as its one line ([`edge_path`]) or arc of a circle ([`edge_circle`]: a
/// circle held as a spline is read as the circle it lies on).
pub(crate) fn line_or_arc(part: &Body, edge: usize) -> Result<PathSeg> {
    if let [s @ PathSeg::Line { .. }] = edge_path(part, edge)?.as_slice() {
        return Ok(*s);
    }
    match edge_circle(part, edge) {
        Some(c) if c.angle < std::f64::consts::TAU => {
            Ok(PathSeg::Arc { a: c.start, center: c.center, axis: Vec3::new(c.axis.x, c.axis.y, c.axis.z), angle: c.angle })
        }
        _ => Err(BentRefusal::ToeNotLineOrArc { edge }),
    }
}

/// The section across toe edge `t`, a fraction `f` of the way along it: both walls from their
/// toes in the plane square to it (see [`bent_groove_weld`]).
fn station(picks: [&BentPick<'_>; 2], t: &Toe, f: f64, across: [f64; 3], [through, hollow]: [bool; 2], tol: f64) -> Result<Station> {
    let (p, y) = cut_frame(picks[0], t, f, across)?;
    let plane = Plane { origin: v3(p), x: v3(across), y: v3(y) };
    let at = |q: [f64; 3]| Vec2::new(affine::distance_along(p, across, q), affine::distance_along(p, y, q));
    let [left, right] = picks;
    let no = |part| BentRefusal::NoSection { part, edge: t.edge };
    let left_pieces = pieces(left, left.faces, &plane, &at)?;
    let left_wall = walk(&left_pieces, Vec2::new(0.0, 0.0), tol).ok_or(no(JointPart::Left))?;
    let right_pieces = pieces(right, right.faces, &plane, &at)?;
    let right_wall = if through {
        let root = left_wall.last().map(|(_, s)| ends(s).1).ok_or(no(JointPart::Left))?;
        through_wall(right, &right_pieces, root, across, &|q: Vec2| affine::parallelogram_point(p, across, y, q.x, q.y), tol)?
            .ok_or(no(JointPart::Right))?
    } else {
        // the second part's toe: where its groove meets its outer faces, the nearest the first's
        // (the cut's origin; a cut across one wall of a channel's end meets its other wall too,
        // just as far across the joint, B15 SM34)
        // (an end on an outer face as the kernel finds it: a bend held as a spline, an extruded
        // channel's, gives no section of its own to meet, B15 SM34)
        let mut right_toe: Option<Vec2> = None;
        for q in right_pieces.iter().flat_map(|(_, s)| <[Vec2; 2]>::from(ends(s))) {
            if right_toe.is_some_and(|r| r.x * r.x + r.y * r.y <= q.x * q.x + q.y * q.y) {
                continue;
            }
            let world = affine::parallelogram_point(p, across, y, q.x, q.y);
            if right.part.closest_to_point(right.outer, &[], world)?.is_some_and(|c| c.distance <= tol) {
                right_toe = Some(q);
            }
        }
        // (square to a round corner of a hollow section the cut runs aslant off the plate it stands on: the plate's sides
        // give no line there, and its face ends on the weld's side)
        if right_toe.is_none() && hollow {
            let points = right_pieces.iter().flat_map(|(_, s)| <[Vec2; 2]>::from(ends(s))).filter(|p| p.y >= -tol);
            right_toe = points.min_by(|&p, &q| cad_geom::section_points::leaning(p, p).total_cmp(&cad_geom::section_points::leaning(q, q)));
        }
        let right_toe = right_toe.ok_or(no(JointPart::Right))?;
        walk(&right_pieces, right_toe, tol).ok_or(no(JointPart::Right))?
    };
    let in_pieces =
        |pieces: &[(usize, Seg2)], wall: &[(usize, Seg2)]| wall.last().is_some_and(|(last, _)| pieces.iter().filter(|(f, _)| f == last).count() > 1);
    let hollow = [in_pieces(&left_pieces, &left_wall), in_pieces(&right_pieces, &right_wall)];
    let faces = [left_wall.iter().map(|&(f, _)| f).collect(), right_wall.iter().map(|&(f, _)| f).collect()];
    let walls = [left_wall.into_iter().map(|(_, s)| s).collect::<Vec<_>>(), right_wall.into_iter().map(|(_, s)| s).collect()];
    Ok(Station { walls, faces, hollow })
}

/// A T joint's through part's wall in a cut, from its face's `pieces` there: along the line of
/// its face, from where a ray from the first part's toe (the cut's origin) along `across` (the
/// cut's `x`) meets the face, as [`crate::weld_groove`]'s straight T joint finds it, to the first
/// part's `root` (`world` places a point of the cut). `None` for a face that gives no line in the
/// cut (not a plane square to it).
///
/// # Errors
/// [`GrooveRefusal::StemOffThroughPart`] where the ray meets the face nowhere among its nearest
/// hits, or at the root (a stem with no groove), or the root is neither on the face nor across a gap from it;
/// [`GrooveRefusal::GrooveFaceInterrupted`] where no one piece of the face in this cut reaches
/// from the ray's hit to the root. Only the cuts are read (a hole or notch between them is not
/// seen, as for every face in [`bent_groove_weld`]).
fn through_wall(
    pick: &BentPick<'_>,
    pieces: &[(usize, Seg2)],
    root: Vec2,
    across: [f64; 3],
    world: &impl Fn(Vec2) -> [f64; 3],
    tol: f64,
) -> Result<Option<Vec<(usize, Seg2)>>> {
    let face = pick.outer[0];
    let lines: Vec<(Vec2, Vec2)> = pieces.iter().filter_map(|&(_, s)| if let Seg2::Line { a, b } = s { Some((a, b)) } else { None }).collect();
    if lines.is_empty() {
        return Ok(None);
    }
    let off = BentRefusal::Groove(GrooveRefusal::StemOffThroughPart { part: JointPart::Left });
    let hits = pick.part.face_hits_by_ray(world(Vec2::new(0.0, 0.0)), across)?;
    let nearest = hits.first().map_or(0.0, |h| h.distance);
    let Some(hit) = hits.iter().take_while(|h| h.distance <= nearest + tol).find(|h| h.face == face) else {
        return Err(off);
    };
    let toe = Vec2::new(hit.distance, 0.0);
    // (a sheet that stands a gap off: the face straight across from its root, as for a straight T joint)
    let root = if pick.part.closest_to_point(&[face], &[], world(root))?.is_some_and(|c| c.distance <= tol) {
        root
    } else {
        let hits = pick.part.face_hits_by_ray(world(root), across)?;
        match hits.first().filter(|h| h.face == face) {
            Some(hit) => Vec2::new(root.x + hit.distance, root.y),
            None => return Err(off),
        }
    };
    if near(toe, root, tol) {
        return Err(off);
    }
    // whole between, in this cut: one piece holds both (along y, which runs along the face's line)
    let holds = |p: Vec2, (a, b): (Vec2, Vec2)| p.y >= a.y.min(b.y) - tol && p.y <= a.y.max(b.y) + tol;
    if !lines.iter().any(|&l| holds(toe, l) && holds(root, l)) {
        return Err(GrooveRefusal::GrooveFaceInterrupted { part: JointPart::Right, face }.into());
    }
    Ok(Some(vec![(face, Seg2::Line { a: toe, b: root })]))
}

/// The cut across toe edge `t` a fraction `f` of the way along it: its origin on the toe and its
/// `y`, out of the weld's face ([`out_of_face`]), square to `across`.
fn cut_frame(pick: &BentPick<'_>, t: &Toe, f: f64, across: [f64; 3]) -> Result<([f64; 3], [f64; 3])> {
    let Some((p, _)) = t.seg.along(f) else {
        return Err(GrooveRefusal::Invalid("a toe edge that does not evaluate").into());
    };
    let p = arr(p);
    let [_, y] = affine::frame_axes(across, out_of_face(pick, t.seg, t.outer, p)?)?;
    Ok((p, y))
}

/// Out of the weld's face at toe point `p` of `seg`: the outward normal of the outer face `outer`
/// there (a plane's on a line; on an arc the bend's, out of the sheet whichever side of the bend
/// is welded), from the kernel.
fn out_of_face(pick: &BentPick<'_>, seg: PathSeg, outer: usize, p: [f64; 3]) -> Result<[f64; 3]> {
    match seg {
        PathSeg::Line { .. } => outer_normal(pick, outer),
        // (one on a flat face may lie a hair off its edge: it follows a free curve)
        PathSeg::Arc { .. } if pick.part.face_plane_normal(outer)?.is_some() => outer_normal(pick, outer),
        PathSeg::Arc { .. } => match pick.part.face_normal_at(outer, v3(p))? {
            Some(n) => Ok(arr(n)),
            None => Err(GrooveRefusal::Invalid("a toe point off its outer face").into()),
        },
        _ => Err(GrooveRefusal::Invalid("a toe edge that is no line or arc").into()),
    }
}

/// Both walls of `section` (read inside toe edge `t`) reach the edge's very ends, those of `at` (0 its
/// start, 1 its end): every end of every line or arc of a wall, placed in the cut there, lies on its face within
/// `tol` (the kernel's closest point). Readings inside the edge cannot see a part that stops short
/// of its end by less than their distance from it (CodeRabbit on #24123).
///
/// # Errors
/// [`BentRefusal::NoSection`] naming the part whose face stops short; the kernel's errors.
fn reaches_ends(picks: [&BentPick<'_>; 2], t: &Toe, section: &Station, across: [f64; 3], at: &[f64], tol: f64) -> Result<()> {
    for &f in at {
        let (p, y) = cut_frame(picks[0], t, f, across)?;
        for ((pick, part), (walls, faces)) in picks.into_iter().zip([JointPart::Left, JointPart::Right]).zip(section.walls.iter().zip(&section.faces))
        {
            for (s, &face) in walls.iter().zip(faces) {
                let whole = crate::weld_surfacing::whole_face(pick.part, face);
                let (a, b) = ends(s);
                for q in [a, b] {
                    let at = affine::parallelogram_point(p, across, y, q.x, q.y);
                    if !pick.part.closest_to_point(&whole, &[], at)?.is_some_and(|c| c.distance <= tol) {
                        return Err(BentRefusal::NoSection { part, edge: t.edge });
                    }
                }
            }
        }
    }
    Ok(())
}

/// The lines and arcs `faces` of `pick` give in `plane` ([`revolved_face_section`]; `at` places a
/// point in it), each with its face.
fn pieces(pick: &BentPick<'_>, faces: &[usize], plane: &Plane, at: &impl Fn([f64; 3]) -> Vec2) -> Result<Vec<(usize, Seg2)>> {
    let mut out = Vec::new();
    for &face in faces {
        for piece in revolved_face_section(pick.part, face, plane)?.unwrap_or_default() {
            out.extend(seg(&piece, at).map(|s| (face, s)));
        }
    }
    Ok(out)
}

/// A wall walked from `toe` through `pieces`: each next line or arc the only one of a face not yet
/// taken that starts or ends within `tol` of where the one before ends, turned to run on. `None`
/// for no first piece or two that could come next.
fn walk(pieces: &[(usize, Seg2)], toe: Vec2, tol: f64) -> Option<Vec<(usize, Seg2)>> {
    let mut wall: Vec<(usize, Seg2)> = Vec::new();
    let mut from = toe;
    loop {
        let next: Vec<(usize, Seg2)> = pieces
            .iter()
            .filter(|(f, _)| !wall.iter().any(|(g, _)| g == f))
            .filter_map(|&(f, s)| {
                let (a, b) = ends(&s);
                if near(a, from, tol) {
                    Some((f, s))
                } else if near(b, from, tol) {
                    Some((f, reversed(&s)))
                } else {
                    None
                }
            })
            .collect();
        match next.as_slice() {
            [] => break,
            [(f, s)] => {
                from = ends(s).1;
                wall.push((*f, *s));
            }
            _ => return None,
        }
    }
    (!wall.is_empty()).then_some(wall)
}

/// The plane the sweep starts in, at the start of `first` (a toe edge and its outer face): origin
/// on the toe, `x` `across`, `y` out of the weld's face ([`out_of_face`]);
/// and whether `across` × `y` runs along the path there (else the path must run the other way).
/// With `check`, a path that does not is refused.
fn start_plane(pick: &BentPick<'_>, first: Option<&(PathSeg, usize)>, across: [f64; 3], check: bool) -> Result<(Plane, bool)> {
    let Some(&(seg, outer)) = first else {
        return Err(GrooveRefusal::Invalid("a toe with no edge").into());
    };
    let (Some((p, d)), start) = (seg.along(0.0), arr(seg.start())) else {
        return Err(GrooveRefusal::Invalid("a toe edge that does not evaluate").into());
    };
    let [_, y] = affine::frame_axes(across, out_of_face(pick, seg, outer, arr(p))?)?;
    let [x, _] = affine::frame_axes(arr(d), y)?;
    let forward = affine::distance_along([0.0; 3], across, x) > 0.0;
    if check && !forward {
        return Err(GrooveRefusal::Invalid("the joint's direction could not be decided at its start").into());
    }
    Ok((Plane { origin: v3(start), x: v3(across), y: v3(y) }, forward))
}

/// The outward normal of `pick`'s outer face `face`.
///
/// # Errors
/// [`GrooveRefusal::OuterFaceNotPlane`] for a face that is not a plane.
fn outer_normal(pick: &BentPick<'_>, face: usize) -> Result<[f64; 3]> {
    match pick.part.face_plane_normal(face)? {
        Some(n) => Ok(n.value),
        None => Err(GrooveRefusal::OuterFaceNotPlane { part: JointPart::Left, face }.into()),
    }
}

/// The middle of edge `edge` of `part`.
fn middle(part: &Body, edge: usize) -> Result<[f64; 3]> {
    match edge_middle(part, edge)? {
        Some(p) => Ok(arr(p)),
        None => Err(GrooveRefusal::Invalid("an edge whose middle the kernel cannot find").into()),
    }
}

fn arr(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

fn v3([x, y, z]: [f64; 3]) -> Vec3 {
    Vec3::new(x, y, z)
}

#[cfg(test)]
#[path = "weld_groove_bent_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
