//! Groove welds round a joint that turns about an axis (#18500, T49): two tubes end to end, the
//! pipe butt weld. The section is read in a plane through the axis and turned a whole turn about
//! it.
//!
//! Each part's groove faces as one chain from the toe ([`chain`], as for straight joints); the
//! axis every groove face and outer face of both parts is turned about ([`common_axis`], proved
//! within the zone tolerance); each face's section in the plane through the axis and the left
//! part's toe ([`revolved_face_section`], in closed form: lines and arcs); the channel between the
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

use cad_values::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel::{
    AxialPiece, Body, ChannelFill, CommonAxis, FaceSurface, FillOptions, KernelError, affine, common_axis, edge_circle, face_surface, fill_channel,
    revolve, revolved_face_section,
};

use crate::weld_groove::{
    ALLOWANCE, GroovePick, GrooveRefusal, JointPart, MARK_HEIGHT, Seam, WeldNote, apart, chain, ends, near, reversed, weld_note, zone_tolerance,
};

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
    #[error("face {face} of the {part:?} part is not turned about the joint's axis")]
    NotAboutTheAxis { part: JointPart, face: usize },
    /// The faces give no axis: every one is a plane or a sphere.
    #[error("the faces give no axis for the joint")]
    AxisUndetermined,
    /// Face `face` of a part is no plane or analytic surface turned about an axis (a spline that
    /// may only follow one): it is not taken unproved.
    #[error("face {face} of the {part:?} part cannot be proved turned about an axis")]
    FaceNotProved { part: JointPart, face: usize },
    /// Face `face` of a part does not run all the way round the axis: an edge of it is not closed.
    /// A groove part way round is not built yet.
    #[error("face {face} of the {part:?} part does not run all the way round the joint: not built yet")]
    NotAllRound { part: JointPart, face: usize },
    /// Groove face `face` of a part gives no one line or arc on the toe's side of the axis that
    /// starts where the wall before it ends ([`revolved_face_section`]): an edge held as the
    /// intersection of two surfaces, or faces that do not meet in the section.
    #[error("face {face} of the {part:?} part gives no section through the joint's axis")]
    NoSection { part: JointPart, face: usize },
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
    let filled = revolved_groove_fill(picks, options)?;
    Ok(RevolvedGrooveWeld { body: filled.turned()?, section: filled.section, turn: filled.turn, fill: filled.fill, zone: filled.zone })
}

/// A groove round an axis filled in its section, not turned yet: [`RevolvedGrooveWeld`]'s fields.
#[derive(Debug)]
pub(crate) struct RevolvedFill {
    pub section: Plane,
    pub turn: Vec2,
    pub fill: ChannelFill,
    zone: f64,
}

impl RevolvedFill {
    /// The weld's body: the fill turned a whole turn about the axis.
    pub fn turned(&self) -> Result<Body> {
        let mut made = revolve(&self.section, std::slice::from_ref(&self.fill.region), Vec2::new(0.0, 0.0), self.turn, TAU)?;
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
    let parts = [JointPart::Left, JointPart::Right];
    let chains = [chain(picks[0], parts[0])?, chain(picks[1], parts[1])?];
    // every face of the joint: left part first, groove faces from the toe, then the outer face
    let mut faces: Vec<(JointPart, &Body, usize)> = Vec::new();
    for ((pick, chain), part) in picks.into_iter().zip(&chains).zip(parts) {
        faces.extend(chain.faces().iter().chain([&pick.outer]).map(|&f| (part, pick.part, f)));
    }
    let named = |i: usize| faces.get(i).map(|&(part, _, face)| (part, face)).ok_or(GrooveRefusal::Invalid("a face index the kernel does not have"));
    let reads: Vec<(&Body, usize)> = faces.iter().map(|&(_, body, f)| (body, f)).collect();
    // each part's outer face, by its place in `faces`
    let outer_at = [chains[0].faces().len(), chains[0].faces().len() + 1 + chains[1].faces().len()];
    // an outer face turned about another axis (an elbow's torus beside a pipe's end, WW4): the
    // axis the other faces give, its part's toe then proved a whole circle about it below
    let mut bent_outer = None;
    let found = match common_axis(&reads)? {
        CommonAxis::NotAbout { face } if outer_at.contains(&face) => {
            let rest: Vec<(&Body, usize)> = reads.iter().enumerate().filter(|&(i, _)| i != face).map(|(_, &r)| r).collect();
            match common_axis(&rest)? {
                about @ CommonAxis::About { .. } => {
                    bent_outer = Some(named(face)?);
                    about
                }
                _ => CommonAxis::NotAbout { face },
            }
        }
        found => found,
    };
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
    let toes = [toe(picks[0], chains[0].toe())?, toe(picks[1], chains[1].toe())?];
    // x along the axis from the left part's toe to the right one's, y out through the left toe
    let axis = if affine::distance_along(origin, axis, toes[0]) <= affine::distance_along(origin, axis, toes[1]) { axis } else { axis.map(|v| -v) };
    let out = [toes[0][0] - origin[0], toes[0][1] - origin[1], toes[0][2] - origin[2]];
    let [_, radial] = affine::frame_axes(axis, out)?;
    let v = |[a, b, c]: [f64; 3]| Vec3::new(a, b, c);
    let section = Plane { origin: v(origin), x: v(axis), y: v(radial) };
    let at = |p: [f64; 3]| Vec2::new(affine::distance_along(origin, axis, p), affine::distance_along(origin, radial, p));
    let zone = zone_tolerance()?;
    let tol = zone * ALLOWANCE;
    // every edge of each groove face (seams aside, which are no rim) an arc about the axis, the
    // arcs of each circle a whole turn: a rim split where a hole's and a chamfer's seams lie
    // apart (the guide's BR11 ring plate) is still all round; a hole or a cut in the face is
    // refused (CodeRabbit on #23817), a face part way round not built yet. An outer face only at
    // its toe (a ring plate's top has a square outline). Each toe placed by its circle, on the
    // section's meridian whatever the tube's turn about the axis
    let [normal, _] = affine::frame_axes(radial, axis)?;
    let arc = |body: &Body, edge: usize| ring(body, edge, origin, [axis, radial, normal], tol);
    let circle = |body: &Body, edge: usize| arc(body, edge).map(|(at, _)| at);
    for ((pick, chain), part) in picks.into_iter().zip(&chains).zip(parts) {
        // an outer face left out of the axis whose toe is off it too: that part is off the axis
        // (BR09: a tube 2 mm out of line, its square end's rims no circles about the axis)
        if let Some((bent, face)) = bent_outer.filter(|(bent, _)| *bent == part)
            && chain.toe().first().and_then(|&e| circle(pick.part, e)).is_none()
        {
            return Err(RevolvedRefusal::NotAboutTheAxis { part: bent, face });
        }
        let topology = pick.part.topology();
        for &face in chain.faces() {
            // each circle (along the axis, radius) with the turn its arcs make
            let mut turns: Vec<(Vec2, f64)> = Vec::new();
            for e in pick.part.rim_edges(&[face])? {
                let Some((at, angle)) = arc(pick.part, e) else {
                    let closed = topology.edge_vertices(e).is_some_and(|[start, end]| start == end);
                    return Err(if closed {
                        GrooveRefusal::GrooveFaceInterrupted { part, face }.into()
                    } else {
                        RevolvedRefusal::NotAllRound { part, face }
                    });
                };
                match turns.iter_mut().find(|(c, _)| near(*c, at, tol)) {
                    Some((_, sum)) => *sum += angle,
                    None => turns.push((at, angle)),
                }
            }
            if turns.iter().any(|(c, sum)| *sum < TAU - tol / c.y.max(tol)) {
                return Err(RevolvedRefusal::NotAllRound { part, face });
            }
        }
    }
    let mut walls: [Vec<Seg2>; 2] = [Vec::new(), Vec::new()];
    for (((pick, chain), part), wall) in picks.into_iter().zip(&chains).zip(parts).zip(&mut walls) {
        let Some(toe) = chain.toe().first().and_then(|&e| circle(pick.part, e)) else {
            return Err(GrooveRefusal::Invalid("a chain with no toe edge").into());
        };
        *wall = wall_of(pick, chain.faces(), part, &section, toe, &at, tol)?;
    }
    // a disc in a ring, both outer faces planes square to the axis (BR11): the walls stand side
    // by side across the radius, so the section is read with x along the radius from the left
    // toe to the right one and y along the axis to the face, and turned about its y axis
    let across = picks.iter().all(|p| matches!(face_surface(p.part, p.outer), Some(FaceSurface::Plane { .. })));
    let (section, turn) = if across {
        let (Some(left), Some(right), Some(root)) = (walls[0].first(), walls[1].first(), walls[0].last()) else {
            return Err(GrooveRefusal::Invalid("a wall with no line or arc").into());
        };
        let [x, y] = cad_geom::section_points::quarter_turn_signs(ends(left).0, ends(right).0, ends(root).1);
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
                && let [Seg2::Line { b, .. }] = walls[k].as_mut_slice()
                && b.y < level
            {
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
        (section, Vec2::new(1.0, 0.0))
    };
    // the depth along the radius where both outer faces are cylinders (along the axis where both
    // are planes), else from the chord
    let cylinders = picks.iter().all(|p| matches!(face_surface(p.part, p.outer), Some(FaceSurface::Cylinder { .. })));
    let depth_normal = (cylinders || across).then(|| Vec2::new(0.0, 1.0));
    let [left_wall, right_wall] = &walls;
    // square ends that touch (a pipe butted to an elbow, WW4): no groove, a flat seam mark round
    // the arrow side as between plates (brett19 on #18500)
    let fill = if let (Some(first), Some(last)) = (left_wall.first(), left_wall.last())
        && apart(left_wall, right_wall, tol).is_some_and(|g| g <= zone)
    {
        let (toe, root) = (ends(first).0, ends(last).1);
        let width = Seam { at: toe, normal: Vec2::new(0.0, 1.0), thickness: cad_geom::section_points::drop_to(toe, root), step: 0.0 }.mark_width();
        let corners = [
            Vec2::new(toe.x - width / 2.0, toe.y),
            Vec2::new(toe.x + width / 2.0, toe.y),
            Vec2::new(toe.x + width / 2.0, toe.y + MARK_HEIGHT),
            Vec2::new(toe.x - width / 2.0, toe.y + MARK_HEIGHT),
        ];
        let region = Region2 { outer: Loop2::polygon(&corners), holes: Vec::new() };
        ChannelFill { region, channel_depth: 0.0, filled_depth: 0.0, through: false, notes: Vec::new() }
    } else {
        match fill_channel(left_wall, right_wall, depth_normal, options)? {
            Ok(fill) => fill,
            Err(refusal) => return Err(GrooveRefusal::Fill { why: refusal.why, fit: refusal.fit }.into()),
        }
    };
    Ok(RevolvedFill { section, turn, fill, zone })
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
fn ring(body: &Body, edge: usize, origin: [f64; 3], [x, y, z]: [[f64; 3]; 3], tol: f64) -> Option<(Vec2, f64)> {
    let circle = edge_circle(body, edge)?;
    let (centre, normal) = ([circle.center.x, circle.center.y, circle.center.z], [circle.axis.x, circle.axis.y, circle.axis.z]);
    let on_axis = [y, z].into_iter().all(|d| affine::distance_along(origin, d, centre).abs() <= tol);
    let square = [y, z].into_iter().all(|d| affine::distance_along([0.0; 3], d, normal).abs() * circle.radius <= tol);
    (on_axis && square).then(|| (Vec2::new(affine::distance_along(origin, x, centre), circle.radius), circle.angle))
}

/// A part's wall in the section plane, from its toe `toe` away from the face: each groove face's
/// one line or arc on the toe's side of the axis (`y` past `tol`), each starting where the one
/// before ends (within `tol`).
fn wall_of(
    pick: &GroovePick<'_>,
    faces: &[usize],
    part: JointPart,
    section: &Plane,
    toe: Vec2,
    at: &impl Fn([f64; 3]) -> Vec2,
    tol: f64,
) -> Result<Vec<Seg2>> {
    let mut wall = Vec::with_capacity(faces.len());
    let mut from = toe;
    for &face in faces {
        let pieces = revolved_face_section(pick.part, face, section)?.unwrap_or_default();
        // (a solid bar's end is one line across the axis: its half on the toe's side, down to the
        // axis, so the weld fills to the centre, BR12)
        let ours: Vec<Seg2> = pieces
            .iter()
            .filter_map(|p| seg(p, at))
            .map(|s| match s {
                Seg2::Line { a, b } if (a.y < -tol && b.y > tol) || (b.y < -tol && a.y > tol) => {
                    let on_axis = Vec2::new(a.x + (b.x - a.x) * a.y / (a.y - b.y), 0.0);
                    if a.y < 0.0 { Seg2::Line { a: on_axis, b } } else { Seg2::Line { a, b: on_axis } }
                }
                s => s,
            })
            .filter(|s| {
                let (a, b) = ends(s);
                a.y > -tol && b.y > -tol && a.y.max(b.y) > tol
            })
            .collect();
        let [s] = ours.as_slice() else {
            return Err(RevolvedRefusal::NoSection { part, face });
        };
        let (a, b) = ends(s);
        let s = if near(a, from, tol) {
            *s
        } else if near(b, from, tol) {
            reversed(s)
        } else {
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
