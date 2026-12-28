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
//! A section that changes along the joint is refused naming the toe edge where it changes (Q217
//! builds some with a notice later). A toe that closes on itself (a tube with rounded corners)
//! and a toe edge that is no line or arc (a free curve, Q200) are not built yet; a tube's joint
//! all the way round is [`crate::weld_groove_revolved`]'s. A J or U face on a flange (a cylinder
//! along the line) gives no section here. A curved T joint takes the stem first (the plate first
//! is refused); a stem standing off its plate is refused, as a straight T joint's is. The plate's
//! face is read in the cuts only: a hole or notch in it between them is not seen.

use std::collections::BTreeMap;

use cad_values::{Plane, Seg2, Vec2, Vec3};
use solidcraft_kernel::{
    Body, ChannelFill, FillOptions, KernelError, PathSeg, affine, edge_circle, edge_middle, edge_path, fill_channel, revolved_face_section, sweep,
};

use crate::weld_groove::{ALLOWANCE, GrooveRefusal, JointPart, WeldNote, ends, near, reversed, same_walls, weld_note, zone_tolerance};
use crate::weld_groove_revolved::seg;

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
    #[error("the Left part's toe does not run as one line of edges from one end to the other")]
    ToeNotOneRun,
    /// The first part's toe closes on itself (a tube with rounded corners): not built yet.
    #[error("the Left part's toe closes on itself: a joint all the way round is not built here yet")]
    ToeClosed,
    /// Toe edge `edge` of the first part is not one line or one arc (a free curve): not built yet
    /// (Q200).
    #[error("toe edge {edge} of the Left part is not one line or one arc: not built yet")]
    ToeNotLineOrArc { edge: usize },
    /// Toe edge `edge` of the first part leaves the plane square to the joint that the toe starts
    /// in, by more than the tolerance.
    #[error("toe edge {edge} of the Left part leaves the plane the joint starts in")]
    ToeNotFlat { edge: usize },
    /// A part's groove gives no section across the first part's toe edge `edge`: no groove face
    /// of it is square to the cut there or turned about the bend (a J face on a flange, an edge
    /// held as the intersection of two surfaces), its faces do not meet one after another from
    /// its toe, or the part does not run alongside the other there, or stops short of the edge's
    /// end.
    #[error("the {part:?} part's groove gives no section across toe edge {edge} of the Left part")]
    NoSection { part: JointPart, edge: usize },
    /// The section across the first part's toe edge `edge` is not the one across its first toe
    /// edge, or changes along the edge: not built yet (Q217).
    #[error("the groove's section changes at toe edge {edge} of the Left part: a section that changes along the joint is not built yet")]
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
    /// The zone tolerance it was built with.
    zone: f64,
}

impl BentGrooveWeld {
    /// The fill's notes in weld words, as [`crate::weld_groove::GrooveWeld::notes`] says them.
    #[must_use]
    pub fn notes(&self) -> Vec<WeldNote> {
        self.fill.notes.iter().map(|note| weld_note(note, self.zone)).collect()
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
}

/// Where along a toe edge `length` long the section is read (fractions of it): twice the
/// tolerance in from each end and in the middle. That the walls reach the edge's very ends is
/// [`reaches_ends`]'s.
fn stations(length: f64, tol: f64) -> [f64; 3] {
    let end = (2.0 * tol / length).min(0.5);
    [end, 0.5, 1.0 - end]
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
    let read = toe_section(picks, false)?;
    let (fill, own) = filled_over(picks, &read, options)?;
    let (body, section, path) = swept_along(picks[0], &read, &fill.region)?;
    Ok(BentGrooveWeld { body, section, path, fill, zone: read.zone, own })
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
    let read = toe_section(picks, false)?;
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
    let Ok((body, start, _)) = swept_along(picks[0], &read, &region) else { return Ok(Some(None)) };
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
    let toe = toe_run(left, tol)?;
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
        affine::distance_along(start, across, middle(right.part, right_toe)?)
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
    let mut sections: Vec<Station> = Vec::with_capacity(toe.len());
    for t in &toe {
        let Some(length) = t.seg.length().filter(|&l| l > 4.0 * tol) else {
            return Err(BentRefusal::NoSection { part: JointPart::Left, edge: t.edge });
        };
        let mut read: Vec<Station> = Vec::with_capacity(3);
        for f in stations(length, tol) {
            read.push(station(picks, t, f, across, through, tol)?);
        }
        let mid = read.swap_remove(1);
        let reference = sections.first().unwrap_or(&mid);
        if read.iter().chain([&mid]).any(|s| !same_walls(&s.walls, &reference.walls, tol)) {
            return Err(BentRefusal::SectionChanges { edge: t.edge });
        }
        reaches_ends(picks, t, &mid, across, tol)?;
        sections.push(mid);
    }
    // every groove face gives a wall somewhere
    for ((pick, part), i) in picks.into_iter().zip(parts).zip(0..) {
        if let Some(&face) = pick.faces.iter().find(|f| !sections.iter().any(|s| s.faces[i].contains(f))) {
            return Err(GrooveRefusal::PicksNotOneChain { part, face }.into());
        }
    }
    let Some(section) = sections.first() else {
        return Err(GrooveRefusal::Invalid("a toe with no edge").into());
    };
    let [left_wall, right_wall] = &section.walls;
    // the depth along y where the second toe is level with the first
    let level = right_wall.first().is_some_and(|s| ends(s).0.y.abs() <= tol);
    let fill = match fill_channel(left_wall, right_wall, level.then(|| Vec2::new(0.0, 1.0)), options)? {
        Ok(fill) => fill,
        Err(refusal) => return Err(GrooveRefusal::Fill { why: refusal.why, fit: refusal.fit }.into()),
    };
    // the sweep starts where `across` × y runs along the path; else from the toe's other end
    let mut path: Vec<(PathSeg, usize)> = toe.iter().map(|t| (t.seg, t.outer)).collect();
    let (plane, forward) = start_plane(left, path.first(), across, false)?;
    if !forward {
        path = path.into_iter().rev().map(|(s, o)| (s.reversed(), o)).collect();
    }
    let (plane, _) = if forward { (plane, true) } else { start_plane(left, path.first(), across, true)? };
    let path: Vec<PathSeg> = path.into_iter().map(|(s, _)| s).collect();
    let body = sweep(&plane, &fill.region, &path)?;
    Ok(BentGrooveWeld { body, section: plane, path, fill, zone })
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
/// end vertex of lowest index), each as its one line or arc ([`line_or_arc`]) running that way.
fn toe_run(pick: &BentPick<'_>, tol: f64) -> Result<Vec<Toe>> {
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
        [] => return Err(BentRefusal::ToeClosed),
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
fn station(picks: [&BentPick<'_>; 2], t: &Toe, f: f64, across: [f64; 3], through: bool, tol: f64) -> Result<Station> {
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
        let outer: Vec<Vec2> = pieces(right, right.outer, &plane, &at)?.iter().flat_map(|(_, s)| <[Vec2; 2]>::from(ends(s))).collect();
        let right_toe = right_pieces
            .iter()
            .flat_map(|(_, s)| <[Vec2; 2]>::from(ends(s)))
            .filter(|p| outer.iter().any(|q| near(*p, *q, tol)))
            .min_by(|p, q| (p.x * p.x + p.y * p.y).total_cmp(&(q.x * q.x + q.y * q.y)))
            .ok_or(no(JointPart::Right))?;
        walk(&right_pieces, right_toe, tol).ok_or(no(JointPart::Right))?
    };
    let faces = [left_wall.iter().map(|&(f, _)| f).collect(), right_wall.iter().map(|&(f, _)| f).collect()];
    let walls = [left_wall.into_iter().map(|(_, s)| s).collect::<Vec<_>>(), right_wall.into_iter().map(|(_, s)| s).collect()];
    Ok(Station { walls, faces })
}

/// A T joint's through part's wall in a cut, from its face's `pieces` there: along the line of
/// its face, from where a ray from the first part's toe (the cut's origin) along `across` (the
/// cut's `x`) meets the face, as [`crate::weld_groove`]'s straight T joint finds it, to the first
/// part's `root` (`world` places a point of the cut). `None` for a face that gives no line in the
/// cut (not a plane square to it).
///
/// # Errors
/// [`GrooveRefusal::StemOffThroughPart`] where the ray meets the face nowhere among its nearest
/// hits, or at the root (a stem with no groove), or the root is not on the face;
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
    if near(toe, root, tol) || !pick.part.closest_to_point(&[face], &[], world(root))?.is_some_and(|c| c.distance <= tol) {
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

/// Both walls of `section` (read inside toe edge `t`) reach the edge's very ends: every end of
/// every line or arc of a wall, placed in the cut at each end of the edge, lies on its face within
/// `tol` (the kernel's closest point). Readings inside the edge cannot see a part that stops short
/// of its end by less than their distance from it (CodeRabbit on #24123).
///
/// # Errors
/// [`BentRefusal::NoSection`] naming the part whose face stops short; the kernel's errors.
fn reaches_ends(picks: [&BentPick<'_>; 2], t: &Toe, section: &Station, across: [f64; 3], tol: f64) -> Result<()> {
    for f in [0.0, 1.0] {
        let (p, y) = cut_frame(picks[0], t, f, across)?;
        for ((pick, part), (walls, faces)) in picks.into_iter().zip([JointPart::Left, JointPart::Right]).zip(section.walls.iter().zip(&section.faces))
        {
            for (s, &face) in walls.iter().zip(faces) {
                let (a, b) = ends(s);
                for q in [a, b] {
                    let at = affine::parallelogram_point(p, across, y, q.x, q.y);
                    if !pick.part.closest_to_point(&[face], &[], at)?.is_some_and(|c| c.distance <= tol) {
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

fn near3(p: Vec3, q: Vec3, tol: f64) -> bool {
    (p.x - q.x).abs() <= tol && (p.y - q.y).abs() <= tol && (p.z - q.z).abs() <= tol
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
