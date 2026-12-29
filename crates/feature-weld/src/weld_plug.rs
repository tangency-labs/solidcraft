//! Plug and slot welds: the body that fills a hole or slot modelled in one part down to the part
//! under it ([`plug_weld`]), flush, convex or concave, to the full depth or partly
//! ([`PlugStyle`]).
//!
//! SolidCraft's own, as the spot welds (`weld_spot`): solidcore and solidcore-ops hold no weld
//! (jyviko and bherbruck on #18409). Every measurement and every body here is a kernel call through
//! the kernel interface, which reads the parts and never changes them; this module adds the weld's
//! rules. The `weld.plug` command and its storage come with #15131.
//!
//! # The geometry
//!
//! The *top part* has the hole; the *part below* lies under it. The hole's *bottom face* is the top
//! part's planar face that faces the part below and holds the hole as an inner loop; its outward
//! normal is the weld's way down. The weld's size is that loop: the hole at the faying surface
//! (AWS A2.4 9.2). A face that faces down with a hole in it but lies above the faying surface (the
//! ceiling of a counterbore from below) is no bottom face: the top found from it is not above it,
//! so it is passed over and the faying face is taken.
//!
//! The *hole's faces* are found from the bottom loop across edges, up to the one face that also
//! touches the faces round the bottom face's outer loop (the part's sides): the *top face*. A hole
//! that reaches a side is open, so it is no plug or slot; so is a hole whose top is not flat and
//! square to the weld, as the walk goes on through it to the sides. The faces between may be
//! anything: a straight wall, a countersink, a counterbore's step. The face the user picks must be
//! one of the hole's faces: its top and bottom faces belong to the part as a whole.
//! [`plug_holes`] lists the part's holes over the part below, for a weld tool that takes the
//! plate's face, a rim or the two parts and finds the hole from them.
//!
//! The fill is those faces closed by two flat caps (the bottom and top loops) and sewn into a
//! solid, so it follows the walls whatever their shape. A partial fill is that solid with
//! everything above `depth` cut off; a convex face is ops' dome (#19532) on the fill's top face; a
//! concave face takes the same dome, turned down, out of it.
//!
//! The *floor* is the face of the part below that a line down from the bottom loop meets first.
//! It must be flat and square to the way down, face up (else the line started inside the part
//! below: the parts overlap) and hold the whole bottom loop: no edge of the floor
//! within the zone tolerance of the loop (the gap added when the parts do not touch), and no loop of
//! the floor inside it. A gap between the parts is not filled: the weld stands on the top part's
//! bottom face, and [`Plug::gap`] names the gap for a notice (AlexanderMech, 26 Nov).
//!
//! Where nothing lies under the hole but the part below stands in it (a tab through its slot,
//! reaching out past the bottom face, or no deeper than the plate), there is no floor and no loop gives the
//! fill: the `standing` module takes the room the plate leaves round the part, closed all round by its metal,
//! and the fill is that room less the part, through the plate, flush or partly (AlexanderMech, 19 Dec, F12). The
//! shoulders of a tab, against the plate at the slot's ends, are no floor either. So is a hole over a floor
//! filled where another part stands in it (a loose post on the base), and one the part below reaches up into (a post in
//! one with its foot). What the `held` module finds in a fill read another way, a mesh too, keeps it from being laid.
//!
//! A floor that ends under the hole (a slot over a part's edge) is refused by [`plug_weld`], as it
//! may be the next plate's hole in a stack; [`plug_on_floor`] welds over the floor that is there:
//! the fill straight above it (W130). A through hole with no part under it is filled shut by
//! [`shut_weld`] (W135): either end may be its top, so the end the click is nearer to is. A hole over
//! several parts is filled over them all, by the `floors` module.
//!
//! A hole in a curved plate (a sleeve on a tube, two rolled plates) has no two flat ends to read: the
//! `curved` module finds and fills it, flush and to the full depth (B24-9).
//!
//! # Not covered
//!
//! A dome needs a top outline that is star-shaped about its centre ([`DomeRefusal::NotStar`]): an
//! L-shaped slot is filled flush or partly, not convex or concave. The ring round a part
//! standing in the hole takes no concave face: a dome takes one outline ([`DomeRefusal::Holes`]).

use std::f64::consts::{FRAC_PI_2, TAU};

use cad_geom::det::DetMath;
use cad_values::Vec3;
use solidcraft_kernel::api::FaceHit;
use solidcraft_kernel::profiles::{self, ProfileCurve as Curve};
use solidcraft_kernel::{Body, BoolOp, DomeRefusal, DomeShape, EdgeCircle, KernelError, PointClass, affine, edge_circle, levels_along_direction};

use crate::weld_build::{NEIGHBOUR_REACH, TOUCH};
use crate::weld_edge::FLUSH_MARK;
use crate::weld_tab_slot::{SlotRefusal, plug_crowned};

mod curved;
mod floors;
mod held;
mod standing;

pub(crate) use floors::{floors_under, open_beside};
pub(crate) use standing::{inner_point, open_room, opening, walled_by};

pub use curved::{CurvedOpening, openings as curved_openings};

/// Why a plug or slot weld is refused.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum PlugRefusal {
    /// Input the weld cannot take: a size out of range, a face the top part does not have.
    #[error("{0}")]
    Invalid(&'static str),
    /// Record face `face` of the top part is not a face of a hole closed all round that opens
    /// onto a planar face facing the part below: no hole's face, the hole's own top or bottom
    /// face, or a hole that reaches the part's sides (a top that is not flat and square to the weld
    /// included).
    #[error("no hole at the pick: click the hole's wall or rim, the plate round it, or the part below through it")]
    NotAHole {
        /// The picked face.
        face: usize,
    },
    /// The hole has no single flat top face square to the way down with a hole in it (a blind hole
    /// from below).
    #[error("the hole has no single flat top face square to the weld")]
    NoTopFace,
    /// The floor, record face `face` of the part below, is not flat, or it is tilted and does not reach
    /// under the whole hole.
    #[error("the part below is not flat under the hole, or is tilted and does not reach under the whole hole")]
    FloorNotFlat { face: usize },
    /// The floor, record face `face` of the part below, does not hold the whole hole: one of its
    /// edges runs under the hole, or it has a hole of its own there.
    #[error("the part below does not reach under the whole hole")]
    FloorShort { face: usize },
    /// The kernel found no closest points between the floor's edges, on record face `face` of the
    /// part below, and the hole's loop, so the floor could not be checked.
    #[error("the part below could not be measured against the hole")]
    FloorUnmeasured { face: usize },
    /// The line down from the hole starts inside the part below: the parts overlap there. Record
    /// face `face` of the part below is the first face it meets, facing down.
    #[error("the part below reaches into the top part under the hole")]
    PartsOverlap { face: usize },
    /// A partial depth reaches `max` or past it, or a concave face's leaves less than [`FLUSH_MARK`]
    /// of weld under it there.
    #[error("the depth reaches {max} or past it")]
    TooDeep { max: f64 },
    /// The hole is in a curved plate, and the style is not flush and full.
    #[error("a plug in a curved plate is built flush and to the full depth only")]
    CurvedPlate,
    /// The weld's face is round, and the ball's cap that no shape asked for means could not be made on it.
    #[error("the weld's round face could not be made as part of a ball")]
    BallCap,
    /// A convex face round a part standing in the hole is higher than half a circle over the gap there: `fits`
    /// is the most.
    #[error("the convex face round the part in the hole is higher than half the gap there: make it at most {fits:.2} mm")]
    CrownTooHigh { fits: f64 },
    /// A part stands in the hole, and the gap round it could not be read: nothing is filled another way.
    #[error("another part stands in the hole, and the gap round it could not be read")]
    Held,
    /// The hole's faces and its two caps do not sew into a solid.
    #[error("the hole's faces do not close into a solid")]
    NotClosed,
    /// The dome of a convex or concave face is refused, in the kernel's words.
    #[error("the weld's face: {0}")]
    Dome(DomeRefusal),
    /// The kernel refused a profile's body, in its words.
    #[error(transparent)]
    Profile(#[from] profiles::ProfileRefused),
    /// A kernel call on a body failed.
    #[error(transparent)]
    Kernel(KernelError),
    /// A placement call refused its numbers, in the kernel's words.
    #[error(transparent)]
    Placement(#[from] affine::AffineRefused),
}

impl From<KernelError> for PlugRefusal {
    fn from(e: KernelError) -> Self {
        match e {
            KernelError::Dome(refusal) => PlugRefusal::Dome(refusal),
            e => PlugRefusal::Kernel(e),
        }
    }
}

type Result<T> = std::result::Result<T, PlugRefusal>;

/// The weld's face.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PlugFace {
    /// Flat, at the top face or at a partial fill's depth (the default, Q32).
    Flush,
    /// Raised by `height` in the middle, with ops' dome `shape` (spherical on round holes only).
    Convex {
        /// The rise in the middle above the flush face.
        height: f64,
        /// The dome's meridian; `None`: spherical on a round hole, elliptical on any other (Q126).
        shape: Option<DomeShape>,
    },
    /// Dished by `depth` in the middle: the dome turned down.
    Concave {
        /// The dip in the middle below the flush face.
        depth: f64,
        /// The dish's meridian; `None`: spherical on a round hole, elliptical on any other (Q126).
        shape: Option<DomeShape>,
    },
}

/// The convex height or concave depth a weld tool proposes when the user has used none before
/// (Q126; the last one used is the tool's to keep). No standard gives a plug weld's crown: ISO 5817
/// only caps excess weld metal (level B: 1 mm + 0.1 b, at most 5 mm).
pub const PROPOSED_CROWN: f64 = 1.0;

/// How deep the weld fills the hole.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PlugFill {
    /// Up to the top face (the default, Q32).
    Full,
    /// Up to `depth` above the bottom face.
    Partial {
        /// The fill's height above the bottom face.
        depth: f64,
    },
}

/// What a plug or slot weld is built with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlugStyle {
    /// The weld's face.
    pub face: PlugFace,
    /// How deep it fills the hole.
    pub fill: PlugFill,
}

impl Default for PlugStyle {
    fn default() -> Self {
        PlugStyle { face: PlugFace::Flush, fill: PlugFill::Full }
    }
}

/// A plug or slot weld's body.
#[derive(Debug)]
pub struct Plug {
    /// The weld, for display: it fills metal the parts do not have.
    pub body: Body,
    /// How far the part below lies from the top part under the hole, when more than the zone
    /// tolerance: the gap is not filled, and the weld tool says so.
    pub gap: Option<f64>,
    /// How far the part below is tilted under the hole, in degrees; 0 where it is square to it.
    pub tilt: f64,
}

fn v3(p: [f64; 3]) -> Vec3 {
    p.into()
}

/// The edges of each loop of record face `face`, its outer loop first.
fn face_loops(b: &Body, face: usize) -> Vec<Vec<usize>> {
    let Some(loops) = b.topology().face_edge_loops(face) else { return Vec::new() };
    loops.into_iter().map(|l| l.into_iter().map(|(edge, _)| edge as usize).collect()).collect()
}

/// The faces that use record edge `edge`.
fn edge_faces(b: &Body, edge: usize) -> Vec<usize> {
    b.topology().edge_uses(edge).map_or(Vec::new(), |uses| uses.map(|u| u.face as usize).collect())
}

/// Where a line down from `at` (against `up`) meets the faces of `b`, nearest first. The line
/// starts `tol` above `at`, so a point the kernel puts a hair inside a part it lies on still meets
/// that part's face first; the distances are from `at`.
fn hits_below(b: &Body, at: [f64; 3], up: [f64; 3], tol: f64) -> Result<Vec<FaceHit>> {
    let from = std::array::from_fn(|i| at[i] + up[i] * tol);
    let mut hits = b.face_hits_by_ray(from, up.map(|v| -v))?;
    for h in &mut hits {
        h.distance = (h.distance - tol).max(0.0);
    }
    Ok(hits)
}

/// The point at the middle of record edge `edge`.
fn edge_middle(b: &Body, edge: usize) -> Result<[f64; 3]> {
    match solidcraft_kernel::edge_middle(b, edge)? {
        Some(p) => Ok(p.into()),
        None => Err(PlugRefusal::Invalid("an edge whose middle the kernel cannot find")),
    }
}

/// The profile curves of record edges `edges` of `b`: each edge's NURBS form when the record has
/// one.
fn curves(b: &Body, edges: &[usize]) -> Result<Vec<Curve>> {
    let mut out = Vec::new();
    for &e in edges {
        let Some(edge) = b.edge_exact(e) else {
            return Err(PlugRefusal::Invalid("an edge the record does not have"));
        };
        out.extend(profiles::curve_pieces(edge.parameters(), edge.interval)?);
    }
    Ok(out)
}

/// How far the box round `b` reaches: its edges added up, at least its diagonal.
fn reach_of(b: &Body) -> Result<f64> {
    let bounds = b.exact_bounds()?;
    let (lo, hi): ([f64; 3], [f64; 3]) = (bounds.min.into(), bounds.max.into());
    Ok(lo.iter().zip(hi).map(|(a, b)| b - a).sum::<f64>())
}

/// How far the part `below` lies under the hole of the top part whose record face `wall` the user
/// picked: from the hole's rim at its bottom face, down the hole's way, to the first face of `below`
/// met, by the kernel's exact ray, as [`plug_weld`] finds its floor. `None` where no loop of the hole
/// has `below` under it. Both parts are read, never changed.
///
/// # Errors
/// [`PlugRefusal::Invalid`] for a face the top part does not have; the other [`PlugRefusal`]s where
/// the face is of no hole the weld takes; the errors of the kernel calls otherwise.
pub fn gap_below(top: &Body, below: &Body, wall: usize) -> Result<Option<f64>> {
    if wall >= top.face_count() {
        return Err(PlugRefusal::Invalid("a face the top part does not have"));
    }
    let tol = profiles::zone_tolerance()?;
    let hole = match find_hole(top, below, wall, tol) {
        Ok(hole) => hole,
        Err(why) => match curved_hole(top, below, wall, tol, why) {
            Ok(h) => return Ok(Some(h.gap)),
            // no loop of the hole with `below` under it
            Err(PlugRefusal::NotAHole { .. }) => return Ok(None),
            Err(e) => return Err(e),
        },
    };
    Ok(hits_below(below, hole.at, hole.up, tol)?.first().map(|h| h.distance))
}

/// The weld that fills the hole of the top part whose record face `wall` the user picked (any face
/// of the hole), down to the part below, in `style`. Both parts are read, never changed.
///
/// # Errors
/// [`PlugRefusal::Invalid`] for a face the top part does not have or a size that is not finite and
/// positive. The other [`PlugRefusal`]s where the parts do not take the weld; the errors of the
/// kernel calls otherwise.
pub fn plug_weld(top: &Body, below: &Body, wall: usize, style: &PlugStyle) -> Result<Plug> {
    plug_among(top, below, &[], wall, style)
}

/// [`plug_weld`] among the parts `others`: what those that stand in the hole hold of it is left out too (a second
/// tab in the slot, a loose post on the part below). They are read, never changed.
///
/// # Errors
/// As [`plug_weld`]'s.
pub(crate) fn plug_among(top: &Body, below: &Body, others: &[&Body], wall: usize, style: &PlugStyle) -> Result<Plug> {
    checked(top, wall, style)?;
    let tol = profiles::zone_tolerance()?;
    let hole = match find_hole(top, below, wall, tol) {
        Ok(hole) => hole,
        Err(why) => {
            let h = curved_hole(top, below, wall, tol, why)?;
            if *style != PlugStyle::default() {
                return Err(PlugRefusal::CurvedPlate);
            }
            if !h.reaches {
                return Err(PlugRefusal::FloorShort { face: h.floor });
            }
            // (round a part standing in it there is no weld yet)
            let body = empty(curved::fill(top, &h)?, others, None, tol)?;
            if held::floor_reaches(&body, below, h.hole.up)? {
                return Err(PlugRefusal::Held);
            }
            return Ok(Plug { body, gap: (h.gap > tol).then_some(h.gap), tilt: 0.0 });
        }
    };
    // (a part standing in the hole is no floor: the fill goes through the plate, the clearance round it: F12 ruling,
    // 19 Dec)
    if hole.room.is_some() {
        let hole = standing::off_its_base(top, below, hole, others, tol);
        let stand: Vec<&Body> = std::iter::once(below).chain(others.iter().copied()).collect();
        let body = filled(top, &hole, style, tol, |room| left_round(room, &stand, &hole, tol))?;
        return Ok(Plug { body, gap: None, tilt: 0.0 });
    }
    let (gap, tilt) = floor_under(top, below, &hole, tol)?;
    let body = filled_among([top, below], hole, others, wall, style, tol, Ok)?;
    Ok(Plug { body, gap: (gap > tol).then_some(gap), tilt })
}

/// [`plug_weld`] where the floor does not reach under the whole hole (W130): the hole filled
/// straight above the floor that is there, its face in `style` on what is filled, round those of `others` that
/// stand in it; round the part below itself where it stands in the hole.
///
/// # Errors
/// As [`plug_weld`]'s; [`PlugRefusal::FloorShort`] where none of the floor lies under the hole.
pub fn plug_on_floor(top: &Body, below: &Body, others: &[&Body], wall: usize, style: &PlugStyle) -> Result<Plug> {
    checked(top, wall, style)?;
    let tol = profiles::zone_tolerance()?;
    let hole = flat_hole(top, below, wall, tol)?;
    if hole.room.is_some() {
        return plug_among(top, below, others, wall, style);
    }
    let (floor, gap, tilt) = floor_at(top, below, &hole, tol)?;
    // shortcut: a tilted floor that is short as well is refused; cut the fill by its outline seen
    // along the hole if a model asks for it
    if tilt > 0.0 {
        return Err(PlugRefusal::FloorNotFlat { face: floor });
    }
    // up past the plate's top, however thick it is
    let height = gap + reach_of(top)?;
    let up = hole.up;
    let body = filled_among([top, below], hole, others, wall, style, tol, |whole| over_floor(whole, below, floor, up, height))?;
    Ok(Plug { body, gap: (gap > tol).then_some(gap), tilt })
}

/// The hole of `top` filled from end to end over a part `below` that lies apart from it, whatever
/// that part has there: one plate of a stack, the gap under it not filled, round those of `others` that stand in
/// it. `None` where the two touch.
///
/// # Errors
/// As [`plug_weld`]'s, but for the floor's reach.
pub fn fill_over_gap(top: &Body, below: &Body, others: &[&Body], wall: usize, style: &PlugStyle) -> Result<Option<Plug>> {
    checked(top, wall, style)?;
    let tol = profiles::zone_tolerance()?;
    let hole = flat_hole(top, below, wall, tol)?;
    if hole.room.is_some() {
        return plug_among(top, below, others, wall, style).map(Some);
    }
    let (_, gap, tilt) = floor_at(top, below, &hole, tol)?;
    if gap <= tol {
        return Ok(None);
    }
    Ok(Some(Plug { body: filled_among([top, below], hole, others, wall, style, tol, Ok)?, gap: Some(gap), tilt }))
}

/// The weld that fills the through hole of `part` whose record face `wall` is given shut, no part
/// lying under it (W135), in `style`: its face at the end of the hole nearer `from` (the point
/// clicked), a partial fill's depth from the other end. What `others` (the parts round it) hold of
/// the hole is left out: round one that stands in it the fill is [`plug_weld`]'s. The parts are read, never changed.
///
/// # Errors
/// As [`plug_weld`]'s.
pub fn shut_weld(part: &Body, others: &[&Body], wall: usize, from: Option<[f64; 3]>, style: &PlugStyle) -> Result<Body> {
    checked(part, wall, style)?;
    let tol = profiles::zone_tolerance()?;
    let (stood, unread) = stood_in(part, others, wall, tol);
    if let Some((i, _)) = stood {
        let rest: Vec<&Body> = others.iter().enumerate().filter(|(k, _)| *k != i).map(|(_, b)| *b).collect();
        return Ok(plug_among(part, others[i], &rest, wall, style)?.body);
    }
    let hole = match shut_hole(part, wall, from, tol) {
        Ok(hole) => hole,
        Err(why) => return shut_curved(part, others, wall, style, why),
    };
    filled(part, &hole, style, tol, |whole| empty(whole, others, unread, tol))
}

/// [`shut_weld`] of a hole through a curved wall, a round tube's; `why` it is no hole with flat ends is the refusal
/// where it is none of these either. Where one of `others` stands in it there is no weld yet, told as such.
fn shut_curved(part: &Body, others: &[&Body], wall: usize, style: &PlugStyle, why: PlugRefusal) -> Result<Body> {
    let Some(hole) = curved_shut_holes(part)?.into_iter().find(|h| h.faces.contains(&wall)) else { return Err(why) };
    if *style != PlugStyle::default() {
        return Err(PlugRefusal::CurvedPlate);
    }
    empty(curved::healed(part, &hole.faces)?, others, None, profiles::zone_tolerance()?)
}

/// The sizes of `style` and the picked face `wall` of `top`, before the kernel is asked anything.
fn checked(top: &Body, wall: usize, style: &PlugStyle) -> Result<()> {
    let positive = |v: f64| v.is_finite() && v > 0.0;
    let sizes_ok = match style.face {
        PlugFace::Flush => true,
        PlugFace::Convex { height, .. } => positive(height),
        PlugFace::Concave { depth, .. } => positive(depth),
    } && match style.fill {
        PlugFill::Full => true,
        PlugFill::Partial { depth } => positive(depth),
    };
    if !sizes_ok {
        return Err(PlugRefusal::Invalid("a size that is not finite and positive"));
    }
    if wall >= top.face_count() {
        return Err(PlugRefusal::Invalid("a face the top part does not have"));
    }
    Ok(())
}

/// `hole` of `top` filled in `style`: the whole of it, then what `trim` leaves of that, then the depth and
/// the face.
fn filled(top: &Body, hole: &Hole, style: &PlugStyle, tol: f64, trim: impl FnOnce(Body) -> Result<Body>) -> Result<Body> {
    let mut fill = trim(match &hole.room {
        Some(room) => room.clone(),
        None => sewn(top, hole, tol)?,
    })?;

    let thickness = hole.thickness;
    let level = match style.fill {
        PlugFill::Full => thickness,
        PlugFill::Partial { depth } if depth >= thickness => return Err(PlugRefusal::TooDeep { max: thickness }),
        PlugFill::Partial { depth } => {
            let cutter = above(&fill, hole.up, hole.at, depth)?;
            fill = solidcraft_kernel::boolean(&fill, &cutter, BoolOp::Cut)?.ok_or(PlugRefusal::NotClosed)?;
            depth
        }
    };

    Ok(match style.face {
        PlugFace::Flush => fill,
        PlugFace::Convex { height, shape } => {
            let face = square_face_at(&fill, hole.up, hole.at, level)?.ok_or(PlugRefusal::NoTopFace)?;
            if face_loops(&fill, face).len() > 1 {
                // round a part standing up through the face: between it and the hole's walls
                plug_crowned(&fill, face, hole.up, top, height).map_err(|why| match why {
                    SlotRefusal::CrownTooHigh { fits } => PlugRefusal::CrownTooHigh { fits },
                    _ => PlugRefusal::Dome(DomeRefusal::Holes),
                })?
            } else {
                domed(&fill, face, height, shape)?
            }
        }
        PlugFace::Concave { depth, .. } if depth > level - FLUSH_MARK => return Err(PlugRefusal::TooDeep { max: level }),
        PlugFace::Concave { depth, shape } => {
            // a prism of the weld's top outline, its lower face domed down, taken out of the fill
            let face = square_face_at(&fill, hole.up, hole.at, level)?.ok_or(PlugRefusal::NoTopFace)?;
            let loops = face_loops(&fill, face);
            // shortcut: the ring round a part standing up through the face (F12) takes no dish: one
            // cut from the outer outline would dip lopsided, deepest at the part; upgrade with a dish
            // swept round the ring, as the convex face is
            if loops.len() > 1 {
                return Err(PlugRefusal::Dome(DomeRefusal::Holes));
            }
            let outline = loops.into_iter().next().ok_or(PlugRefusal::NoTopFace)?;
            let tool = profiles::extrude_curves(&curves(&fill, &outline)?, hole.up, thickness, true)?;
            let low = square_face_at(&tool, hole.up, hole.at, level)?.ok_or(PlugRefusal::NoTopFace)?;
            let dished = domed(&tool, low, depth, shape)?;
            solidcraft_kernel::boolean(&fill, &dished, BoolOp::Cut)?.ok_or(PlugRefusal::NotClosed)?
        }
    })
}

/// `hole` of `top`, read empty over the part under it, filled in `style`: what `trim` leaves of the whole of it, less
/// those of `others` that stand in it. Where one does, the room it stands in is the hole, no loop read. Refused where
/// `below`, the part under it, reaches up into what is left all the same.
fn filled_among(
    [top, below]: [&Body; 2],
    hole: Hole,
    others: &[&Body],
    wall: usize,
    style: &PlugStyle,
    tol: f64,
    trim: impl FnOnce(Body) -> Result<Body>,
) -> Result<Body> {
    let (stood, unread) = stood_in(top, others, wall, tol);
    let hole = match stood {
        Some((_, stood)) => stood.facing(hole.up),
        None => hole,
    };
    filled(top, &hole, style, tol, |whole| {
        let whole = trim(whole)?;
        if hole.room.is_some() {
            return left_round(whole, others, &hole, tol);
        }
        let whole = empty(whole, others, unread, tol)?;
        let [_, high] = levels_along_direction(below, v3(hole.at), v3(hole.up))?;
        if high > TOUCH && held::floor_reaches(&whole, below, hole.up)? { Err(PlugRefusal::Held) } else { Ok(whole) }
    })
}

/// The hole of `top` with wall `wall` that one of `others` stands in, and which of them that is; where none is found,
/// what kept the kernel from reading one of them, for [`empty`].
fn stood_in(top: &Body, others: &[&Body], wall: usize, tol: f64) -> (Option<(usize, Hole)>, Option<PlugRefusal>) {
    let near: Vec<(usize, &Body)> = others.iter().copied().enumerate().filter(|(_, other)| !apart(top, other).unwrap_or(false)).collect();
    // (of several, those near the opening of `wall` alone: a plate has a bolt in each of its holes, and reading one takes
    // two cuts, the opening one)
    let opening = if near.len() > 1 { opening(top, wall) } else { None };
    let mut unread = None;
    for (i, other) in near {
        if opening.as_ref().is_some_and(|room| apart(room, other).unwrap_or(false)) {
            continue;
        }
        match standing::holes(top, other, Some(wall), tol).map(|holes| holes.into_iter().next()) {
            Ok(Some(hole)) => return (Some((i, hole)), None),
            Ok(None) => {}
            Err(why) => unread = unread.or(Some(why)),
        }
    }
    (None, unread)
}

/// `fill`, a hole in which none of `others` was found to stand, once none of them holds room of it. One that does is
/// refused, never filled round another way: with `unread`, what kept the kernel from reading a part there, if anything
/// did. That tells nothing where it was in another hole.
fn empty(fill: Body, others: &[&Body], unread: Option<PlugRefusal>, tol: f64) -> Result<Body> {
    for other in others {
        match apart(&fill, other) {
            Ok(true) => continue,
            Ok(false) => {}
            Err(why) => return Err(unread.unwrap_or(why)),
        }
        match held::holds_room(&fill, other, tol) {
            Ok(false) => {}
            Ok(true) => return Err(unread.unwrap_or(PlugRefusal::Held)),
            Err(why) => return Err(unread.unwrap_or(why)),
        }
    }
    Ok(fill)
}

/// What the `parts` that stand in `hole` leave of its room, `room`. The inside of a pipe among them stays open. Refused
/// where a mesh stands there too: it cannot be cut out.
fn left_round(room: Body, parts: &[&Body], hole: &Hole, tol: f64) -> Result<Body> {
    let mut fill = room;
    for &part in parts {
        if apart(&fill, part)? {
            continue;
        }
        if part.is_mesh() {
            if held::holds_room(&fill, part, tol)? {
                return Err(PlugRefusal::Held);
            }
            continue;
        }
        let hollows = standing::hollows(part, hole.up, hole.at, hole.thickness, tol)?;
        for tool in std::iter::once(part).chain(&hollows) {
            fill = solidcraft_kernel::boolean(&fill, tool, BoolOp::Cut)?.ok_or(PlugRefusal::NotClosed)?;
        }
    }
    Ok(fill)
}

/// `hole` of `top` filled by its walls: its faces and two caps, sewn.
fn sewn(top: &Body, hole: &Hole, tol: f64) -> Result<Body> {
    let others: Vec<usize> = (0..top.face_count()).filter(|f| !hole.faces.contains(f)).collect();
    let walls = solidcraft_kernel::remove_faces(top, &others)?;
    let bottom_cap = profiles::planar_faces(&curves(top, &hole.bottom_loop)?)?;
    let top_cap = profiles::planar_faces(&curves(top, &hole.top_loop)?)?;
    let sewn = solidcraft_kernel::stitch(&[&walls, &bottom_cap, &top_cap], tol)?;
    if sewn.open_edge_count()? > 0 {
        return Err(PlugRefusal::NotClosed);
    }
    Ok(sewn)
}

/// A closed hole of the top part over the part below, for a weld tool to match its picks against
/// ([`plug_holes`]).
#[derive(Debug, Clone, PartialEq)]
pub struct PlugHole {
    /// The hole's own faces (its walls and steps): any of them names the hole to [`plug_weld`].
    pub faces: Vec<usize>,
    /// The part's faces the hole opens onto: its top face, then its bottom face.
    pub ends: [usize; 2],
    /// The way up, out of the part below.
    pub up: [f64; 3],
    /// A point of the hole's rim on the bottom face.
    pub at: [f64; 3],
    /// The part below stands in the hole (a tab in its slot) rather than under it.
    pub standing: bool,
}

/// Every closed hole of `top` with a flat top face that opens onto a face facing `below`, in the
/// order found: what a face of the plate, a rim or the two parts picked can mean. A hole open at
/// the part's side or with no flat top is left out. Then those in a curved plate. Both parts are read, never changed.
///
/// # Errors
/// The errors of the kernel calls.
pub fn plug_holes(top: &Body, below: &Body) -> Result<Vec<PlugHole>> {
    let tol = profiles::zone_tolerance()?;
    let mut out: Vec<PlugHole> = holes_over(top, Some(below), None, tol)?.into_iter().map(listed).collect();
    // (a curved face the kernel cannot read hides none of the others)
    out.extend(curved::holes(top, below, tol).unwrap_or_default().into_iter().map(|h| h.hole));
    Ok(out)
}

/// Every closed hole through `part` with flat ends, whatever lies under it, each once, with either
/// end as its top: what a pick can mean where no part lies under the hole ([`shut_weld`]).
///
/// # Errors
/// The errors of the kernel calls.
pub fn through_holes(part: &Body) -> Result<Vec<PlugHole>> {
    let mut out: Vec<PlugHole> = Vec::new();
    for hole in holes_over(part, None, None, profiles::zone_tolerance()?)? {
        if !out.iter().any(|o| o.faces.iter().any(|f| hole.faces.contains(f))) {
            out.push(listed(hole));
        }
    }
    Ok(out)
}

/// [`through_holes`] for those that open onto a curved face: a hole through a round tube's wall. The tube's bore is
/// none.
///
/// # Errors
/// The errors of the kernel calls.
pub fn curved_shut_holes(part: &Body) -> Result<Vec<PlugHole>> {
    Ok(curved::through(part, None, profiles::zone_tolerance()?)?.into_iter().map(|(hole, _)| hole).collect())
}

/// The smallest hole or slot width a plug weld may be laid in, in a part `thickness` thick (mm): the thickness
/// and 8 mm (AWS D1.1/D1.1M:2025, 4.5.5.1).
fn least_hole(thickness: f64) -> f64 {
    thickness + 8.0
}

/// The widest one: the smallest and 3 mm, or 2 1/4 times the thickness, whichever is greater (the same clause).
fn widest_hole(thickness: f64) -> f64 {
    (least_hole(thickness) + 3.0).max(2.25 * thickness)
}

/// The longest slot in a part `thickness` thick: ten times the thickness (AWS D1.1/D1.1M:2025, 4.5.5.2).
fn longest_slot(thickness: f64) -> f64 {
    10.0 * thickness
}

/// The hole of `part` with face `wall`, read from each end: the part's thickness, the hole's width there and,
/// where it is not round, its length. Empty where it cannot be read.
fn hole_sizes(part: &Body, wall: usize, tol: f64) -> Vec<(f64, f64, Option<f64>)> {
    holes_over(part, None, Some(wall), tol).unwrap_or_default().iter().filter_map(|hole| hole_size(part, hole)).collect()
}

/// [`hole_sizes`] of one `hole`, at its bottom face.
fn hole_size(part: &Body, hole: &Hole) -> Option<(f64, f64, Option<f64>)> {
    if let Some(rim) = round_loop(part, &hole.bottom_loop).ok()? {
        return Some((hole.thickness, 2.0 * rim.first()?.radius, None));
    }
    // (each edge's two ends and seven points between: a slot's straight sides give its width)
    let mut points = Vec::new();
    for &e in &hole.bottom_loop {
        for k in 0..=8 {
            points.push(solidcraft_kernel::datum::point_along_edge(part, e, f64::from(k) / 8.0).ok()?.0.into());
        }
    }
    let [width, length] = cad_geom::vector::narrowest_span(&points, hole.up)?;
    Some((hole.thickness, width, Some(length)))
}

/// How wide the hole of `top` with face `wall` is where it meets `below` (the faying surface), whether it is
/// a slot, not round, and how long a slot is from end to end: what a plug weld's symbol gives (ISO 2553:2019 5.6,
/// 5.7; JIS Z 3021:2016 5.7). None where a part stands in the hole, in a curved plate, and for a hole that cannot
/// be read.
pub fn faying_width(top: &Body, below: &Body, wall: usize) -> Option<(f64, bool, Option<f64>)> {
    let hole = find_hole(top, below, wall, profiles::zone_tolerance().ok()?).ok().filter(|hole| hole.room.is_none())?;
    hole_size(top, &hole).map(|(_, width, length)| (width, length.is_some(), length))
}

/// Where the round hole of `top` with face `wall` meets `below`: the middle of its rim there, the way up out of it, and its
/// diameter. None where [`faying_width`] has none, and for a slot.
pub(crate) fn round_mouth(top: &Body, below: &Body, wall: usize) -> Option<([f64; 3], [f64; 3], f64)> {
    let hole = find_hole(top, below, wall, profiles::zone_tolerance().ok()?).ok().filter(|hole| hole.room.is_none())?;
    let rim = round_loop(top, &hole.bottom_loop).ok()??;
    let first = rim.first()?;
    Some((first.center.into(), hole.up, 2.0 * first.radius))
}

/// How the hole of `part` with face `wall` is past what the standard allows a plug or slot weld, in words
/// that go on from its name; `None` where it is not, or cannot be read. Its larger end counts.
pub fn past_widest(part: &Body, wall: usize) -> Option<String> {
    let tol = profiles::zone_tolerance().ok()?;
    hole_sizes(part, wall, tol).into_iter().find_map(|(t, width, length)| {
        let (most, longest) = (widest_hole(t), longest_slot(t));
        if width > most + tol {
            return Some(format!(
                "is {width:.2} mm wide, more than the {most:.2} mm a plug weld's may be in a part {t:.2} mm thick (AWS D1.1:2025, 4.5.5.1)"
            ));
        }
        length.filter(|l| *l > longest + tol).map(|l| {
            format!("is {l:.2} mm long, more than the {longest:.2} mm a slot weld's may be in a part {t:.2} mm thick (AWS D1.1:2025, 4.5.5.2)")
        })
    })
}

/// How the hole of `part` with face `wall` is smaller than the standard asks of a plug or slot weld's, as
/// [`past_widest`] says it. Its smaller end counts.
pub fn under_least(part: &Body, wall: usize) -> Option<String> {
    let tol = profiles::zone_tolerance().ok()?;
    hole_sizes(part, wall, tol).into_iter().find_map(|(t, width, _)| {
        let least = least_hole(t);
        (width < least - tol).then(|| {
            format!("is {width:.2} mm wide, less than the {least:.2} mm a plug weld's must be in a part {t:.2} mm thick (AWS D1.1:2025, 4.5.5.1)")
        })
    })
}

/// Whether `hole` of `part` is a tube's bore and no hole in a sheet: all round it the part is a wall, thinner than
/// the hole is deep. Read from the outline of the face it ends on; a hole with an end that is not flat is none.
pub fn is_bore(part: &Body, hole: &PlugHole) -> bool {
    depth_of(part, hole).is_some_and(|deep| walled(part, hole, deep))
}

/// Whether `hole` of `part` is a tube's inside though `seat` stands in it: a ring round it ([`is_bore`]) that goes on past
/// an end of that part, standing higher than it. One no higher is filled round it (AlexanderMech, 24 Dec).
pub fn is_bore_round(part: &Body, hole: &PlugHole, seat: &Body) -> bool {
    let Some(deep) = depth_of(part, hole) else { return false };
    let Ok([low, high]) = levels_along_direction(seat, v3(hole.at), v3(hole.up)) else { return false };
    low.max(deep - high) > TOUCH && walled(part, hole, deep)
}

/// How deep `hole` of `part` is; none where its ends are not flat and square to it.
fn depth_of(part: &Body, hole: &PlugHole) -> Option<f64> {
    part.face_square_level(hole.ends[0], v3(hole.up), v3(hole.at)).ok().flatten().map(|l| l.level)
}

/// Whether `part` is a wall all round `hole`, thinner than `deep`.
fn walled(part: &Body, hole: &PlugHole, deep: f64) -> bool {
    let Some(outline) = face_loops(part, hole.ends[1]).into_iter().next() else { return false };
    let thin = |p: [f64; 3]| part.closest_to_point(&hole.faces, &[], p).ok().flatten().is_some_and(|c| c.distance < deep);
    // (each edge's two ends and seven points between, as in [`hole_sizes`]; a sheet is told by the first)
    let along = |e: usize| (0..=8).all(|k| solidcraft_kernel::datum::point_along_edge(part, e, f64::from(k) / 8.0).is_ok_and(|q| thin(q.0.into())));
    !outline.is_empty() && outline.into_iter().all(along)
}

/// Each of `edges` of `b` by its two ends and seven points between.
fn points_along(b: &Body, edges: &[usize]) -> Result<Vec<[f64; 3]>> {
    let mut points = Vec::new();
    for &e in edges {
        for k in 0..=8 {
            points.push(solidcraft_kernel::datum::point_along_edge(b, e, f64::from(k) / 8.0)?.0.into());
        }
    }
    Ok(points)
}

/// Where the hole `hole` of `top` runs on in `below` with the same outline, so that nothing of `below` lies under it: a
/// face of the hole there, and how far under `top` it begins. `None` where none does; a tube's bore ([`is_bore`]) is none.
pub(crate) fn runs_on(top: &Body, hole: &PlugHole, below: &Body) -> Option<(usize, f64)> {
    let holes = through_holes(below).ok()?;
    if holes.is_empty() {
        return None;
    }
    let of_hole = |e: &usize| edge_faces(top, *e).iter().any(|f| hole.faces.contains(f));
    let rim: Vec<usize> = face_loops(top, hole.ends[1]).concat().into_iter().filter(of_hole).collect();
    let points = points_along(top, &rim).ok()?;
    let level = |face: usize| Some(below.face_square_level(face, v3(hole.up), v3(hole.at)).ok()??.level);
    holes.into_iter().find_map(|h| {
        let gap = -level(h.ends[0])?.max(level(h.ends[1])?);
        let on_wall = |p: &[f64; 3]| {
            let q = affine::parallelogram_point(*p, hole.up, [0.0; 3], -gap, 0.0);
            below.closest_to_point(&h.faces, &[], q).ok().flatten().is_some_and(|c| c.distance <= TOUCH)
        };
        if gap < -TOUCH || points.is_empty() || !points.iter().all(on_wall) || is_bore(below, &h) {
            return None;
        }
        Some((*h.faces.first()?, gap.max(0.0)))
    })
}

/// Every closed hole through `part` with flat ends, once from each end: a stack is read up from its rim on
/// the lower face, whichever that is.
///
/// # Errors
/// The errors of the kernel calls.
pub fn holes_either_way(part: &Body) -> Result<Vec<PlugHole>> {
    Ok(holes_over(part, None, None, profiles::zone_tolerance()?)?.into_iter().map(listed).collect())
}

fn listed(h: Hole) -> PlugHole {
    PlugHole { faces: h.faces, ends: [h.top, h.bottom], up: h.up, at: h.at, standing: h.room.is_some() }
}

/// Where the hole of `top` over `below` whose face is `wall` opens: the middle of its outline on
/// the top face, and the way up out of it. Where a plug weld's symbol points.
///
/// Among the parts `others`, as [`plug_among`] fills it.
///
/// # Errors
/// As [`gap_below`].
pub(crate) fn mouth_among(top: &Body, below: &Body, others: &[&Body], wall: usize) -> Result<([f64; 3], [f64; 3])> {
    let tol = profiles::zone_tolerance()?;
    match find_hole(top, below, wall, tol) {
        Ok(hole) if hole.room.is_some() => mouth(top, &standing::off_its_base(top, below, hole, others, tol)),
        Ok(hole) => mouth(top, &hole),
        Err(why) => curved_hole(top, below, wall, tol, why).map(|h| (h.mouth, h.hole.up)),
    }
}

/// As `mouth_among` of a hole with no part under it, filled by [`shut_weld`] from `from`.
///
/// # Errors
/// As [`shut_weld`].
pub fn shut_mouth(part: &Body, wall: usize, from: Option<[f64; 3]>) -> Result<([f64; 3], [f64; 3])> {
    let tol = profiles::zone_tolerance()?;
    match shut_hole(part, wall, from, tol) {
        Ok(hole) => mouth(part, &hole),
        Err(why) => curved::through(part, from, tol)?.into_iter().find(|(h, _)| h.faces.contains(&wall)).map(|(h, at)| (at, h.up)).ok_or(why),
    }
}

fn mouth(top: &Body, hole: &Hole) -> Result<([f64; 3], [f64; 3])> {
    let outline = match &hole.room {
        Some(room) => {
            let face = square_face_at(room, hole.up, hole.at, hole.thickness)?.ok_or(PlugRefusal::NoTopFace)?;
            curves(room, face_loops(room, face).first().ok_or(PlugRefusal::NoTopFace)?)?
        }
        None => curves(top, &hole.top_loop)?,
    };
    let bounds = profiles::planar_faces(&outline)?.exact_bounds()?;
    let (lo, hi): ([f64; 3], [f64; 3]) = (bounds.min.into(), bounds.max.into());
    let middle = std::array::from_fn(|i| f64::midpoint(lo[i], hi[i]));
    // (the middle of a box round an outline that leans lies off the outline's plane: put back onto it)
    let level = affine::distance_along(hole.at, hole.up, middle);
    Ok((affine::parallelogram_point(middle, hole.up, [0.0; 3], hole.thickness - level, 0.0), hole.up))
}

/// A hole of the top part: its record faces and edges.
struct Hole {
    /// The bottom face and the hole's loop on it.
    bottom: usize,
    bottom_loop: Vec<usize>,
    /// The hole's faces, its top face and the loop on it.
    faces: Vec<usize>,
    top: usize,
    top_loop: Vec<usize>,
    /// The top face's level above the bottom face.
    thickness: f64,
    /// The way up, out of the part below, and a point of the bottom loop.
    up: [f64; 3],
    at: [f64; 3],
    /// Where the part below stands in the hole (a tab in its slot) rather than under it: the room it stands
    /// in, through the plate. The fill is what the part leaves of it, and no loop is read.
    room: Option<Body>,
}

impl Hole {
    /// This hole with its top at the end that looks along `up`.
    fn facing(self, up: [f64; 3]) -> Hole {
        if affine::distance_along([0.0; 3], up, self.up) >= 0.0 {
            return self;
        }
        Hole {
            bottom: self.top,
            bottom_loop: self.top_loop,
            top: self.bottom,
            top_loop: self.bottom_loop,
            up: self.up.map(|v| -v),
            at: affine::parallelogram_point(self.at, self.up, [0.0; 3], self.thickness, 0.0),
            ..self
        }
    }
}

/// The hole of the top part `t` that face `picked` belongs to, opening onto a face that faces the
/// part below `b` at the faying surface: a candidate whose top is not more than `tol` above it is
/// passed over (brett19 on #22646).
fn find_hole(t: &Body, b: &Body, picked: usize, tol: f64) -> Result<Hole> {
    holes_over(t, Some(b), Some(picked), tol)?.into_iter().next().ok_or(PlugRefusal::NotAHole { face: picked })
}

/// The hole of a curved plate that face `wall` belongs to, where its reading as one with flat ends was
/// refused with `why`; that refusal where it is none.
fn curved_hole(top: &Body, below: &Body, wall: usize, tol: f64, why: PlugRefusal) -> Result<curved::CurvedHole> {
    curved::hole(top, below, wall, tol).ok().flatten().ok_or(why)
}

/// [`find_hole`] for what is built on flat floors only: a curved plate's hole is asked here where the
/// part below does not reach under all of it, or is itself holed there, and is refused so.
fn flat_hole(top: &Body, below: &Body, wall: usize, tol: f64) -> Result<Hole> {
    find_hole(top, below, wall, tol).map_err(|why| match curved_hole(top, below, wall, tol, why) {
        Ok(h) => PlugRefusal::FloorShort { face: h.floor },
        Err(why) => why,
    })
}

/// The through hole of `t` that face `picked` belongs to, no part under it: its top is the end
/// whose level is nearer `from`, the first found where neither is.
fn shut_hole(t: &Body, picked: usize, from: Option<[f64; 3]>, tol: f64) -> Result<Hole> {
    let mut best: Option<(f64, Hole)> = None;
    for hole in holes_over(t, None, Some(picked), tol)? {
        let level = |q: [f64; 3]| (0..3).map(|i| (q[i] - hole.at[i]) * hole.up[i]).sum::<f64>();
        let off = from.map_or(0.0, |q| (level(q) - hole.thickness).abs());
        if best.as_ref().is_none_or(|(d, _)| off < d - tol) {
            best = Some((off, hole));
        }
    }
    best.map(|(_, hole)| hole).ok_or(PlugRefusal::NotAHole { face: picked })
}

/// The holes of the top part `t` over the part below `b`, as [`find_hole`] reads them. With
/// `picked`: the one that face belongs to, and what keeps it from being a plug's hole is the
/// error where no other face of the part gives it one: a tube's end is a face with the bore in it, and
/// a hole drilled through the tube's wall opens onto the bore too (B24-2). With none: every hole closed all round with a flat top; the others are passed over.
/// With no `b`: whatever lies under them, a hole through the part once from each end.
fn holes_over(t: &Body, b: Option<&Body>, picked: Option<usize>, tol: f64) -> Result<Vec<Hole>> {
    // the holes the part below stands in first, read from the room round it. One the kernel cannot read is told
    // where its face is picked, never read another way, and hides no other hole
    let read = b.map_or(Ok(Vec::new()), |b| standing::holes(t, b, picked, tol));
    let missed = read.is_err();
    let (mut found, mut unread) = match read {
        Ok(found) => (found, None),
        Err(why) => (Vec::new(), picked.map(|_| why)),
    };
    if picked.is_some() && !found.is_empty() {
        return Ok(found);
    }
    let mut refused: Option<PlugRefusal> = None;
    let n = t.face_count();
    let face_edges: Vec<Vec<usize>> = (0..n).map(|f| face_loops(t, f).concat()).collect();
    let across = |edges: &[usize], not: usize| -> Vec<usize> {
        let mut v: Vec<usize> = edges.iter().flat_map(|&e| edge_faces(t, e)).filter(|&f| f != not).collect();
        v.sort_unstable();
        v.dedup();
        v
    };
    for bottom in 0..n {
        let Some(normal) = t.face_plane_normal(bottom)? else { continue };
        let down = normal.value;
        let loops = face_loops(t, bottom);
        let Some((outer_loop, inner)) = loops.split_first() else { continue };
        // the stops of this bottom face's way up, found once for all its loops
        let mut stop: Option<Vec<bool>> = None;
        // whether the part below lies wholly under this bottom face, asked once and only where it is needed
        let mut all_under: Option<bool> = None;
        for bottom_loop in inner {
            let up = down.map(|v| -v);
            // the loop must face the part below: the point of it nearest above that part, so a
            // step down in the part below is not read as the floor (W130)
            let mut under: Option<(f64, [f64; 3])> = None;
            if let Some(b) = b {
                for &e in bottom_loop {
                    let p = edge_middle(t, e)?;
                    let Some(d) = hits_below(b, p, up, tol)?.first().map(|h| h.distance) else { continue };
                    if under.is_none_or(|(least, _)| d < least) {
                        under = Some((d, p));
                    }
                    if d <= tol {
                        break;
                    }
                }
            }
            // (a round rim is one edge: where its middle lies over another part, all along it)
            if under.is_none()
                && let (Some(b), Some(&first)) = (b, bottom_loop.first())
                && *all_under.get_or_insert_with(|| {
                    edge_middle(t, first).is_ok_and(|on| levels_along_direction(b, v3(on), v3(up)).is_ok_and(|[_, high]| high <= TOUCH))
                })
            {
                'rim: for &e in bottom_loop {
                    for k in [0, 1, 2, 3, 5, 6, 7] {
                        let p: [f64; 3] = solidcraft_kernel::datum::point_along_edge(t, e, f64::from(k) / 8.0)?.0.into();
                        let Some(d) = hits_below(b, p, up, tol)?.first().map(|h| h.distance) else { continue };
                        if under.is_none_or(|(least, _)| d < least) {
                            under = Some((d, p));
                        }
                        if d <= tol {
                            break 'rim;
                        }
                    }
                }
            }
            // (a part narrower than those points lie apart, a bar across a slot)
            if under.is_none()
                && all_under == Some(true)
                && let Some(b) = b
            {
                under = rim_over(t, b, bottom_loop, up, tol).unwrap_or(None);
            }
            // (nothing under it: no hole over the part below)
            if b.is_some() && under.is_none() {
                continue;
            }
            let Some(at) = under.map(|(_, p)| p).or(bottom_loop.first().and_then(|&e| edge_middle(t, e).ok())) else { continue };
            // A flat face square to the weld with a hole in it is a stop: the top, or a step inside
            // the hole (a counterbore's). The part's outside is everything reached from the faces
            // round the bottom face without crossing a stop; the hole is everything reached from
            // the bottom loop the same way. A stop next to both is the top; a stop next to the hole
            // only is a step, and the hole goes on through it. Chamfered or split outer edges are
            // just more outside (CodeRabbit on #22646).
            if stop.is_none() {
                let mut flags = vec![false; n];
                for (g, s) in flags.iter_mut().enumerate() {
                    *s = g != bottom && t.face_square_level(g, v3(up), v3(at))?.is_some() && face_loops(t, g).len() >= 2;
                }
                stop = Some(flags);
            }
            let stop = stop.as_deref().unwrap_or(&[]);
            let walk = |from: Vec<usize>, region: &mut Vec<usize>, met: &mut Vec<usize>| {
                let mut stack = from;
                while let Some(f) = stack.pop() {
                    if f == bottom || region.contains(&f) || met.contains(&f) {
                        continue;
                    }
                    if stop.get(f).copied().unwrap_or(false) {
                        met.push(f);
                        continue;
                    }
                    region.push(f);
                    stack.extend(across(face_edges.get(f).map_or(&[][..], Vec::as_slice), f));
                }
            };
            let (mut outside, mut outer_stops) = (Vec::new(), Vec::new());
            walk(across(outer_loop, bottom), &mut outside, &mut outer_stops);
            let (mut faces, mut stops) = (Vec::new(), Vec::new());
            walk(across(bottom_loop, bottom), &mut faces, &mut stops);
            loop {
                let steps: Vec<usize> = stops.iter().copied().filter(|g| !outer_stops.contains(g) && !faces.contains(g)).collect();
                if steps.is_empty() {
                    break;
                }
                for g in steps {
                    stops.retain(|&s| s != g);
                    faces.push(g);
                    let next = across(face_edges.get(g).map_or(&[][..], Vec::as_slice), g);
                    walk(next, &mut faces, &mut stops);
                }
            }
            // the picked face must be the hole's own: the top face is the part's, and a pick of it
            // would name whichever hole comes first
            if picked.is_some_and(|p| !faces.contains(&p)) {
                continue;
            }
            // (the part below stands in it: found above)
            if found.iter().any(|h| h.room.is_some() && h.faces.iter().any(|f| faces.contains(f))) {
                continue;
            }
            if faces.iter().any(|f| outside.contains(f)) {
                refused = refused.or(picked.map(|face| PlugRefusal::NotAHole { face }));
                continue;
            }
            let [top] = stops[..] else {
                refused = refused.or(picked.map(|_| PlugRefusal::NoTopFace));
                continue;
            };
            let Some(thickness) = t.face_square_level(top, v3(up), v3(at))?.map(|l| l.level) else {
                refused = refused.or(picked.map(|_| PlugRefusal::NoTopFace));
                continue;
            };
            // not the faying surface: a face above it, as a counterbore's ceiling from below
            if thickness <= tol {
                continue;
            }
            let top_loop: Vec<usize> = face_edges
                .get(top)
                .map_or(Vec::new(), |es| es.iter().copied().filter(|&e| edge_faces(t, e).iter().any(|g| faces.contains(g))).collect());
            let hole = Hole { bottom, bottom_loop: bottom_loop.clone(), faces, top, top_loop, thickness, up, at, room: None };
            // (what the kernel could not read was in another hole where the part holds nothing of this one)
            if let (Some(b), Some(why)) = (b, unread.take()) {
                empty(sewn(t, &hole, tol)?, &[b], Some(why), tol)?;
            }
            // (asked for all the holes, one a part reaches up into that was missed above is not listed as an empty one)
            if picked.is_none()
                && let Some(b) = b
                && levels_along_direction(b, v3(at), v3(up))?[1] > TOUCH
                && let Ok(fill) = sewn(t, &hole, tol)
                && (held::floor_reaches(&fill, b, up)? || (missed && held::holds_room(&fill, b, tol)?))
            {
                continue;
            }
            found.push(hole);
            if picked.is_some() && b.is_some() {
                return Ok(found);
            }
        }
    }
    let refused = unread.or(refused);
    match refused {
        Some(why) if found.is_empty() => Err(why),
        _ => Ok(found),
    }
}

/// How far under the rim `rim` of a hole of `t` the part `b`, all of it under the hole, lies at its highest there, within
/// [`NEIGHBOUR_REACH`], and the point of the rim over it: the middle of the stretch of the rim that runs over `b`, however
/// short. `None` where none does.
fn rim_over(t: &Body, b: &Body, rim: &[usize], up: [f64; 3], tol: f64) -> Result<Option<(f64, [f64; 3])>> {
    let Some(&first) = rim.first() else { return Ok(None) };
    let at = edge_middle(t, first)?;
    let column = profiles::extrude_curves(&curves(t, rim)?, up.map(|v| -v), NEIGHBOUR_REACH, true)?;
    if apart(&column, b)? {
        return Ok(None);
    }
    let Some(held) = solidcraft_kernel::boolean(&column, b, BoolOp::Intersect)? else { return Ok(None) };
    let mut edges: Vec<usize> = (0..held.face_count()).flat_map(|f| face_loops(&held, f).concat()).collect();
    edges.sort_unstable();
    edges.dedup();
    let mut best: Option<(f64, [f64; 3])> = None;
    for e in edges {
        let q = edge_middle(&held, e)?;
        let p = affine::parallelogram_point(q, up, [0.0; 3], -affine::distance_along(at, up, q), 0.0);
        if t.closest_to_point(&[], rim, p)?.is_none_or(|c| c.distance > tol) {
            continue;
        }
        let Some(d) = hits_below(b, p, up, tol)?.first().map(|h| h.distance) else { continue };
        if best.is_none_or(|(least, _)| d < least) {
            best = Some((d, p));
        }
    }
    Ok(best)
}

/// Whether the boxes of `a` and `b` share no room, so the bodies share none.
fn apart(a: &Body, b: &Body) -> Result<bool> {
    let (a, b) = (a.exact_bounds()?, b.exact_bounds()?);
    let [a_lo, a_hi, b_lo, b_hi]: [[f64; 3]; 4] = [a.min, a.max, b.min, b.max].map(Into::into);
    Ok((0..3).any(|i| a_lo[i] >= b_hi[i] || b_lo[i] >= a_hi[i]))
}

/// What of `fill` stands over record face `floor` of `b`: in the prism of the floor's outer loop,
/// `height` up from it, and out of those of its holes.
fn over_floor(fill: Body, b: &Body, floor: usize, up: [f64; 3], height: f64) -> Result<Body> {
    let mut kept = fill;
    for (i, edges) in face_loops(b, floor).iter().enumerate() {
        let prism = profiles::extrude_curves(&curves(b, edges)?, up, height, true)?;
        let op = if i == 0 { BoolOp::Intersect } else { BoolOp::Cut };
        // (a hole of the floor elsewhere under the plate takes nothing)
        if i > 0 && apart(&kept, &prism)? {
            continue;
        }
        kept = solidcraft_kernel::boolean(&kept, &prism, op)?.ok_or(PlugRefusal::FloorShort { face: floor })?;
    }
    Ok(kept)
}

/// The floor under the hole, a record face of `b` flat and facing up, the gap down to it from the
/// hole of `t`, and how many degrees it is off square to the hole's way: tilted, the gap is the one at the
/// hole's middle, the hole is filled down to its own rim as over any gap, and the weld tool says so (W30).
fn floor_at(t: &Body, b: &Body, hole: &Hole, tol: f64) -> Result<(usize, f64, f64)> {
    let first = hits_below(b, hole.at, hole.up, tol)?;
    let Some(hit) = first.first() else {
        return Err(PlugRefusal::NotAHole { face: hole.bottom });
    };
    let (floor, gap) = (hit.face, hit.distance);
    let Some(n) = b.face_plane_normal(floor)? else {
        return Err(PlugRefusal::FloorNotFlat { face: floor });
    };
    // a floor facing down: the line started inside the part below (brett19 on #22646)
    let along = affine::distance_along([0.0; 3], hole.up, n.value);
    if along <= 0.0 {
        return Err(PlugRefusal::PartsOverlap { face: floor });
    }
    if b.face_square_level(floor, v3(hole.up), v3(hole.at))?.is_some() {
        return Ok((floor, gap, 0.0));
    }
    let bounds = profiles::planar_faces(&curves(t, &hole.bottom_loop)?)?.exact_bounds()?;
    let (lo, hi): ([f64; 3], [f64; 3]) = (bounds.min.into(), bounds.max.into());
    let middle = std::array::from_fn(|i| f64::midpoint(lo[i], hi[i]));
    let under = hits_below(b, middle, hole.up, tol)?.into_iter().find(|hit| hit.face == floor);
    let Some(under) = under else { return Err(PlugRefusal::FloorShort { face: floor }) };
    Ok((floor, under.distance, along.min(1.0).det_acos().to_degrees()))
}

/// The gap under the hole and the floor's tilt, once the floor is found ([`floor_at`]) and holds the
/// whole bottom loop.
fn floor_under(t: &Body, b: &Body, hole: &Hole, tol: f64) -> Result<(f64, f64)> {
    let (floor, gap, tilt) = floor_at(t, b, hole, tol)?;
    // (under the far side of the hole a tilted floor lies at most twice as deep as under its middle)
    let deepest = if tilt > 0.0 { 2.0 * gap } else { gap };
    let down = hole.up.map(|v| -v);
    // no edge of the floor under the loop: none closer to it than the gap
    let rims = b.rim_edges(&[floor])?;
    for &e in &hole.bottom_loop {
        let Some(closest) = b.closest_to_edge_of(&[], &rims, t, e)? else {
            return Err(PlugRefusal::FloorUnmeasured { face: floor });
        };
        if closest.distance <= deepest + tol {
            return Err(PlugRefusal::FloorShort { face: floor });
        }
    }
    // no loop of the floor inside the loop: one point of each, against the loop's prism down to it.
    // The prism runs on past the floor by the top part's own size, so a floor loop at the gap lies
    // inside it, not on its end face, at any scale.
    let prism = profiles::extrude_curves(&curves(t, &hole.bottom_loop)?, down, deepest + reach_of(t)?, true)?;
    for l in face_loops(b, floor) {
        let Some(&e) = l.first() else { continue };
        let q = edge_middle(b, e)?;
        if prism.classify_point(v3(q))? != PointClass::Outside {
            return Err(PlugRefusal::FloorShort { face: floor });
        }
    }
    Ok((gap, tilt))
}

/// A block holding everything of `fill` above `depth` along `up` from `at`: a square in the plane at
/// that depth, wider than the fill's box reaches from it, extruded up as far. It does not lean on
/// the plate's outline, so a hole that widens past it is still cut (CodeRabbit on #22646).
fn above(fill: &Body, up: [f64; 3], at: [f64; 3], depth: f64) -> Result<Body> {
    // the box's edges added up are at least its diagonal: no point of the fill is farther from
    // the square's middle than that plus the depth
    let reach = reach_of(fill)? + depth;
    block(std::array::from_fn(|i| at[i] + up[i] * depth), up, reach, reach)
}

/// A block standing on the plane through `centre` square to `up`, `height` high, its sides `half` out from
/// `centre`.
pub(crate) fn block(centre: [f64; 3], up: [f64; 3], half: f64, height: f64) -> Result<Body> {
    // the kernel chooses a direction itself when x runs along up
    let [_, u] = affine::orthonormal_axes(up, [1.0, 0.0, 0.0])?;
    let w = affine::apply_point(&affine::rotation([0.0; 3], up, FRAC_PI_2)?, u);
    let corner = |a: f64, b: f64| std::array::from_fn(|i| centre[i] + (u[i] * a + w[i] * b) * half);
    let square = [corner(-1.0, -1.0), corner(1.0, -1.0), corner(1.0, 1.0), corner(-1.0, 1.0)];
    let sides: Vec<Curve> = (0..4).map(|i| Curve::Line { start: square[i], end: square[(i + 1) % 4] }).collect();
    Ok(profiles::extrude_curves(&sides, up, height, true)?)
}

/// The dome of `height` on record face `face` of `body` in `shape`; with none, spherical where the
/// face is round and elliptical otherwise.
fn domed(body: &Body, face: usize, height: f64, shape: Option<DomeShape>) -> Result<Body> {
    match solidcraft_kernel::dome(body, face, height, shape.unwrap_or(DomeShape::Spherical), false) {
        // the kernel's dome takes a rim of one edge only, and by its own exact check misses some of
        // those by the way the plate faces (B24-1), so the rim is read here before it is called oval
        Err(KernelError::Dome(DomeRefusal::SphericalNeedsCircle)) => {
            let ball = round_rim(body, face).and_then(|rim| rim.map(|rim| ball_cap(body, face, &rim, height)).transpose());
            match (ball, shape) {
                (Ok(Some(made)), _) => Ok(made),
                (Ok(None), None) => Ok(solidcraft_kernel::dome(body, face, height, DomeShape::Elliptical, false)?),
                (Ok(None), Some(_)) => Err(PlugRefusal::Dome(DomeRefusal::SphericalNeedsCircle)),
                (Err(_), None) => Err(PlugRefusal::BallCap),
                (Err(why), Some(_)) => Err(why),
            }
        }
        r => Ok(r?),
    }
}

/// The edges round face `face` of `body` where they make one whole circle.
fn round_rim(body: &Body, face: usize) -> Result<Option<Vec<EdgeCircle>>> {
    let loops = face_loops(body, face);
    let [rim] = &loops[..] else { return Ok(None) };
    round_loop(body, rim)
}

/// The edges `rim` of `body` where they make one whole circle.
fn round_loop(body: &Body, rim: &[usize]) -> Result<Option<Vec<EdgeCircle>>> {
    let tol = profiles::zone_tolerance()?;
    let Some(arcs) = rim.iter().map(|&e| edge_circle(body, e)).collect::<Option<Vec<_>>>() else { return Ok(None) };
    let Some(first) = arcs.first() else { return Ok(None) };
    let same = |a: &EdgeCircle| {
        let (p, q): ([f64; 3], [f64; 3]) = (first.center.into(), a.center.into());
        (a.radius - first.radius).abs() <= tol && p.iter().zip(q).all(|(p, q)| (p - q).abs() <= tol)
    };
    let turn: f64 = arcs.iter().map(|a| a.angle).sum();
    let whole = (turn - TAU).abs() * first.radius <= tol && arcs.iter().all(same);
    Ok(whole.then_some(arcs))
}

/// `body` with the ball's cap of `height` in place of its round flat face `face`, whose edges are `rim`:
/// the cap turned about the circle's axis, a piece from each edge so that their ends meet, and sewn on.
fn ball_cap(body: &Body, face: usize, rim: &[EdgeCircle], height: f64) -> Result<Body> {
    let tol = profiles::zone_tolerance()?;
    let Some(n) = body.face_plane_normal(face)?.map(|n| n.value) else { return Err(PlugRefusal::NoTopFace) };
    let mut sheets = vec![solidcraft_kernel::remove_faces(body, &[face])?];
    for arc in rim {
        let (centre, start): ([f64; 3], [f64; 3]) = (arc.center.into(), arc.start.into());
        let out: [f64; 3] = std::array::from_fn(|i| (start[i] - centre[i]) / arc.radius);
        // the ball through the rim and the crest, its middle `deep` under the face
        let radius = (arc.radius * arc.radius + height * height) / (2.0 * height);
        let deep = radius - height;
        let up_by = |h: f64| -> [f64; 3] { std::array::from_fn(|i| centre[i] + n[i] * h) };
        // turning about this axis goes from `out` towards `n`
        let across = affine::apply_point(&affine::rotation([0.0; 3], n, -FRAC_PI_2)?, out);
        let profile = [
            Curve::Arc { center: up_by(-deep), axis: across, reference: out, radius, start: deep.det_atan2(arc.radius), end: FRAC_PI_2 },
            Curve::Line { start: up_by(height), end: centre },
            Curve::Line { start: centre, end: start },
        ];
        let piece = profiles::revolve_curves(&profile, centre, (*arc.axis).into(), arc.angle, true, None)?;
        let mut flat = Vec::new();
        for f in 0..piece.face_count() {
            if piece.face_plane_normal(f)?.is_some() {
                flat.push(f);
            }
        }
        sheets.push(solidcraft_kernel::remove_faces(&piece, &flat)?);
    }
    let made = solidcraft_kernel::stitch(&sheets.iter().collect::<Vec<_>>(), tol)?;
    if made.open_edge_count()? > 0 {
        return Err(PlugRefusal::NotClosed);
    }
    Ok(made)
}

/// The face of `body` square to `up` at `level` above `at`.
fn square_face_at(body: &Body, up: [f64; 3], at: [f64; 3], level: f64) -> Result<Option<usize>> {
    for f in 0..body.face_count() {
        if let Some(l) = body.face_square_level(f, v3(up), v3(at))?
            && (l.level - level).abs() <= l.tolerance
        {
            return Ok(Some(f));
        }
    }
    Ok(None)
}

#[cfg(test)]
#[path = "weld_plug_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
