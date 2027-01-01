//! Stud welds: the collar ring a stud weld leaves round a stud's foot ([`stud_weld`]), and where
//! it sits: from the stud's foot edge, from the stud's side face and the face it stands on, or
//! from a point and a diameter with no stud modelled ([`stud_site_from_edge`],
//! [`stud_site_from_side`], [`stud_site_at_point`]; Q174). The stud is the user's own part; the
//! weld is the collar only (Q53).
//!
//! SolidCraft's own, as [`crate::weld_spot`] is: every measurement and every body is a kernel call;
//! this module adds the weld's rules and sizes. The `weld.stud` command and its storage come with
//! #15131.
//!
//! # The geometry
//!
//! A ring about the stud's axis from the stud's side (radius `d / 2`) out to `outer / 2` on the
//! face, `height` up the stud, its outside a convex circular arc (Q175, as a ceramic ferrule forms
//! it) meeting the face square at the toe. Display only: the parts are never changed.
//!
//! On a round face, a tube's or a bar's, it is that ring, its two walls run on along the stud down to the face as it
//! falls away and ended by it; inside a hollow the face, which rises, ends it.
//!
//! # Where it sits
//!
//! The tolerances are the stud rows of [`crate::weld_tolerance`] (Q190): a foot standing off the
//! face past the gap band is bridged by the collar, with a notice, while the gap is less than the
//! collar's height; a foot sunk into the face and a stud leaning past ISO 13920's angle give a
//! notice; a collar reaching past the face's edge is refused with the outer diameter that fits.
//!
//! # Sizes
//!
//! [`proposed_collar`]: drawn arc stud welding with a ceramic ferrule or shielding gas (ISO 4063
//! 783) takes ISO 13918:2017 Table 7 (unthreaded studs, UD: weld collar d3 and h4, guidance values,
//! welding position PA) at the stud's diameter, between its rows by straight lines and past its
//! ends in proportion (Q203). ISO 13918 gives no collar for short-cycle (784) or tip-ignition
//! (786) studs, which are flanged: those take proportions of the diameter, not from a standard.
//! Capacitor discharge drawn arc (785) is built as short-cycle: ISO 14555:2017 A.2.1.2 c) calls
//! it similar to the short-cycle process, for studs of 3 to 10 mm.

use cad_geom::det::DetMath;
use cad_geom::foot_outline::{FootOutline, FootSide};
use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, TAU};

use cad_values::Vec3;
use solidcraft_kernel::api::record::brep::{Curve as RecordCurve, Surface};
use solidcraft_kernel::curves as curve;
use solidcraft_kernel::profiles::{self, ProfileCurve as Curve};
use solidcraft_kernel::{Body, BoolOp, FaceSurface, KernelError, affine, boolean, edge_circle, face_surface};

use crate::weld::{OnPart, OnPartWhat, Outside, Under, WeldSettings};
use crate::weld_repeat;
use crate::weld_rolled::{Round, dot};
use crate::weld_seam::{add, len, scale, sub};
use crate::weld_spot::positive;
use crate::weld_surfacing::whole_face;
use crate::weld_tolerance::{Deviation, Joint, Level, Sizes};

mod melted;
use melted::{FootWeld, Oval, Shape};

/// Why a stud weld is refused.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum StudRefusal {
    /// Input the weld cannot take: a size, point or axis out of range, or sizes the model cannot
    /// hold.
    #[error("{0}")]
    Invalid(&'static str),
    /// The picked edge is not a circle, or the picked side face not a cylinder.
    #[error("the picked {0} is not the round foot of a stud: pick its foot edge or its round side")]
    NotRound(&'static str),
    /// The face the stud stands on is neither flat nor a cylinder.
    #[error("the face the stud stands on is neither flat nor round (a cylinder): stud welds on other curved faces are not built yet")]
    FaceNotFlat,
    /// The round face the stud stands on turns away under its collar by more than an eighth of a turn, or, inside a
    /// hollow, rises past the collar.
    #[error("the stud is too wide for how the face it stands on curves: take a thinner stud, or a larger tube")]
    FaceTooTight,
    /// The stud's foot stands `gap` off the face: as much as the collar is high or more, so no
    /// collar reaches the face.
    #[error("the stud's foot stands {gap} off the face, more than the collar bridges: move it down by at least {by}")]
    OffFace { gap: f64, by: f64 },
    /// The collar reaches past the edge of the face the stud stands on; `fits` is the largest outer
    /// diameter that stays on it.
    #[error("the stud stands {:.2} mm from the edge of the face, too near for its collar: move it in, or make it thinner", .fits / 2.0)]
    CollarPastEdge { fits: f64 },
    /// The stud's foot lies outside the face it stands on.
    #[error("the stud's foot lies outside the face: pick the face it stands on")]
    FootOffFace,
    /// The hole a weld-on part stands over reaches as far as its foot, or what is melted under it.
    #[error("the hole under the part is {hole:.2} mm wide where its foot is {foot:.2} mm: too little of the foot stands on the sheet to weld")]
    HoleTooWide { hole: f64, foot: f64 },
    /// A weld-on part whose weld is built on flat faces only stands on a round one.
    #[error("this part stands on a flat face only: move it to a flat face")]
    NeedsFlat,
    /// The outline of the part's foot is neither round nor closed by straight sides that turn one way.
    #[error("the foot of the part is neither round nor of straight sides: pick another part, or weld it with a fillet weld")]
    FootShape,
    /// Another of these, told of a weld-on part in the words for it ([`WeldSettings::told_of_part`]).
    #[error("{0}")]
    OfPart(String),
    /// The stud's axis does not meet the face square, and its foot was given by its side face.
    #[error("the stud is not square to the face: pick its foot edge instead")]
    NotSquare,
    /// The kernel refused a profile's body, in its words.
    #[error(transparent)]
    Profile(#[from] profiles::ProfileRefused),
    /// A curve call the kernel refused, in its words.
    #[error(transparent)]
    Curve(#[from] curve::CurveRefused),
    /// A kernel call on a body failed.
    #[error(transparent)]
    Kernel(#[from] KernelError),
    /// A placement call refused its numbers, in the kernel's words.
    #[error(transparent)]
    Placement(#[from] affine::AffineRefused),
}

type Result<T> = std::result::Result<T, StudRefusal>;

fn bad<T>(why: &'static str) -> Result<T> {
    Err(StudRefusal::Invalid(why))
}

/// The stud welding process (ISO 4063), which sets the collar a new weld opens with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StudProcess {
    /// 783: drawn arc stud welding with a ceramic ferrule or shielding gas.
    DrawnArc,
    /// 784: short-cycle drawn arc stud welding; also 785, capacitor discharge drawn arc, which
    /// ISO 14555:2017 A.2.1.2 c) calls similar to it.
    ShortCycle,
    /// 786: capacitor discharge stud welding with tip ignition.
    TipIgnition,
}

/// A stud weld's collar: its outer diameter on the face and its height up the stud.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StudCollar {
    pub outer: f64,
    pub height: f64,
}

/// ISO 13918:2017 Table 7 (UD), `(d1, d3, h4)`: the stud's diameter, the weld collar's diameter and
/// height, guidance values.
const UD: [(f64, f64, f64); 6] = [(6.0, 8.5, 4.0), (8.0, 11.0, 4.0), (10.0, 13.0, 4.0), (12.0, 16.0, 5.0), (14.6, 18.5, 6.0), (16.0, 21.0, 7.0)];

/// The collar a new weld on a stud of diameter `d` opens with, by `process` (Q176, Q203).
pub fn proposed_collar(d: f64, process: StudProcess) -> StudCollar {
    match process {
        StudProcess::DrawnArc => {
            let (first, last) = (UD[0], UD[UD.len() - 1]);
            let (outer, height) = if d <= first.0 {
                (first.1 * d / first.0, first.2 * d / first.0)
            } else if d >= last.0 {
                (last.1 * d / last.0, last.2 * d / last.0)
            } else {
                let i = UD.iter().position(|r| r.0 >= d).unwrap_or(UD.len() - 1).max(1);
                let (a, b) = (UD[i - 1], UD[i]);
                let f = (d - a.0) / (b.0 - a.0);
                (a.1 + f * (b.1 - a.1), a.2 + f * (b.2 - a.2))
            };
            StudCollar { outer, height }
        }
        // shortcut: no standard gives these collars (ISO 13918's short-cycle and tip-ignition studs
        // are flanged); proportions proposed 27 Nov, the user changes them. Replace if a source turns up.
        StudProcess::ShortCycle => StudCollar { outer: 1.15 * d, height: 0.15 * d },
        StudProcess::TipIgnition => StudCollar { outer: 1.05 * d, height: 0.05 * d },
    }
}

/// One stud weld.
#[derive(Debug, Clone, PartialEq)]
pub struct StudWeld {
    /// The middle of the stud's foot, on the face it stands on.
    pub at: [f64; 3],
    /// The stud's axis, out of the face (need not be unit).
    pub axis: [f64; 3],
    /// The stud's diameter at its foot.
    pub diameter: f64,
    pub collar: StudCollar,
}

/// Something about a stud weld the user should know, though it builds.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum StudNotice {
    /// The stud's axis leans `degrees` off the face's normal; the collar is built round the stud's
    /// axis.
    Tilted { degrees: f64 },
    /// The stud's foot stands `by` above the face; the collar bridges the gap.
    Gap { by: f64 },
    /// The stud's foot lies `by` into the face.
    Sunk { by: f64 },
    /// The stud's diameter at its foot, for its symbol: its own part's, or the one asked at a point.
    Size { diameter: f64 },
    /// Where a weld-on part's foot stands (W207): its middle on the face, the unit way into the face, how far it reaches
    /// from there on every side and at most (a round one: its radius twice), and how much of its weld (mm³) lies in the
    /// parts' own metal and is no weld metal added.
    Foot { at: [f64; 3], down: [f64; 3], inner: f64, outer: f64, melted: f64 },
}

/// A stud weld's collar, and what the user should know about it.
#[derive(Debug)]
pub struct Stud {
    pub body: Body,
    /// The stud's diameter at its foot.
    pub diameter: f64,
    pub notices: Vec<StudNotice>,
}

/// The collar of `weld`.
///
/// # Errors
/// [`StudRefusal::Invalid`] for a point, axis or size that is not usable (a collar no wider than the
/// stud), and sizes the model cannot hold. The errors of the kernel calls otherwise.
pub fn stud_weld(weld: &StudWeld) -> Result<Body> {
    let [r, ro, h] = checked(weld)?;
    let [a, u] = affine::orthonormal_axes(weld.axis, [1.0, 0.0, 0.0]).or_else(|_| affine::orthonormal_axes(weld.axis, [0.0, 1.0, 0.0]))?;
    let v = affine::apply_point(&affine::rotation([0.0; 3], a, FRAC_PI_2)?, u);
    // (a row of studs is one collar moved)
    weld_repeat::body("stud collar", &[r, ro, h], &weld_repeat::frame([u, v, a], weld.at), || collar_body(weld.at, [a, u], [r, ro, h], 0.0))
}

/// The radii of `weld`'s collar at the stud and at the toe, and its height, after [`stud_weld`]'s checks.
fn checked(weld: &StudWeld) -> Result<[f64; 3]> {
    let (r, ro, h) = (weld.diameter / 2.0, weld.collar.outer / 2.0, weld.collar.height);
    if !(positive(r) && positive(h) && ro.is_finite() && ro > r) {
        return bad("a stud diameter or collar that is not finite and positive, or a collar no wider than the stud");
    }
    if !weld.at.iter().all(|v| v.is_finite()) || weld.axis == [0.0; 3] || !weld.axis.iter().all(|v| v.is_finite()) {
        return bad("a stud point or axis that is not finite, or a zero axis");
    }
    let reach = weld.at.iter().fold(0.0_f64, |m, c| m.max(c.abs())) + ro + h;
    if !reach.is_finite() || reach > profiles::MAX_COORD {
        return bad("a stud so large that it passes the model's size limit");
    }
    Ok([r, ro, h])
}

/// The collar of `weld` on the round face `round`, met at the weld's point, whose unit normal there is `n`:
/// [`stud_weld`]'s, run on past the face and ended by it.
///
/// # Errors
/// [`StudRefusal::FaceTooTight`]; [`stud_weld`]'s.
fn on_round(weld: &StudWeld, round: &Round, n: [f64; 3]) -> Result<Body> {
    let [r, ro, h] = checked(weld)?;
    let [a, x] = affine::orthonormal_axes(weld.axis, round.axis)?;
    let (big, convex) = (round.radius, round.outward(n));
    // how far from the stud's line the collar reaches round the face, and how far the face falls away `off` from a crest
    let lean = (1.0 - dot(a, n) * dot(a, n)).max(0.0).sqrt();
    let widest = big * lean + ro;
    let sag = |off: f64| big - (big * big - off * off).sqrt();
    if widest > FRAC_1_SQRT_2 * big || (!convex && sag(r) >= h) {
        return Err(StudRefusal::FaceTooTight);
    }
    // past the face all round, not to the far side of its cylinder
    let deep = 2.0 * sag(widest) + h;
    let y = affine::apply_point(&affine::rotation([0.0; 3], a, FRAC_PI_2)?, x);
    // (the collar's seam along none of the face's own directions, as [`Round::askew`])
    let from = scale(add(x, y), FRAC_1_SQRT_2);
    let off = sub(round.centre, weld.at);
    let mut sizes = vec![r, ro, h, big, f64::from(u8::from(convex))];
    sizes.extend([x, y, a].iter().flat_map(|axis| [dot(*axis, round.axis), dot(*axis, off)]));
    weld_repeat::body("stud collar on a round face", &sizes, &weld_repeat::frame([x, y, a], weld.at), || {
        let collar = collar_body(weld.at, [a, from], [r, ro, h], deep)?;
        let past = 2.0 * (ro + h + deep);
        let op = if convex { BoolOp::Cut } else { BoolOp::Intersect };
        boolean(&collar, &round.solid([-past, past])?, op)?.ok_or(StudRefusal::FaceTooTight)
    })
}

/// The cylinder of the round face `face` of `base` as seen from `p`, the unit normal of the face there, and the pieces
/// the kernel holds that face in ([`whole_face`]).
///
/// # Errors
/// [`StudRefusal::FaceNotFlat`] for a face that is no cylinder, [`StudRefusal::FootOffFace`] where it does not reach
/// under `p`.
fn round_under(base: &Body, face: usize, p: [f64; 3]) -> Result<(Round, [f64; 3], Vec<usize>)> {
    let Some(FaceSurface::Cylinder { origin, axis, radius }) = face_surface(base, face) else {
        return Err(StudRefusal::FaceNotFlat);
    };
    let (origin, axis): ([f64; 3], [f64; 3]) = (origin.into(), axis.vec().into());
    let centre = add(origin, scale(axis, affine::distance_along(origin, axis, p)));
    let out = sub(p, centre);
    if len(out) <= profiles::zone_tolerance()? {
        return Err(StudRefusal::FootOffFace);
    }
    let way = scale(out, 1.0 / len(out));
    let on = vec3(add(centre, scale(way, radius)));
    let faces = whole_face(base, face);
    for &piece in &faces {
        if let Some(n) = base.face_normal_at(piece, on)? {
            let n = if dot(n.into(), way) < 0.0 { scale(way, -1.0) } else { way };
            return Ok((Round { centre, axis, way, radius }, n, faces));
        }
    }
    Err(StudRefusal::FootOffFace)
}

/// The foot of the stud whose round side is face `side` of `stud`, its axis along unit `axis`, on the round face `face`
/// of `base`: the end of its side nearest that face, or where its axis meets the face with the stud there, cut to its curve.
fn foot_on_round(stud: &Body, side: usize, base: &Body, face: usize, axis: [f64; 3]) -> Result<[f64; 3]> {
    let faces = whole_face(base, face);
    let mut ends: Vec<[f64; 3]> = Vec::new();
    for e in stud.rim_edges(&[side])? {
        let Some(RecordCurve::Circle { frame: end, .. }) = stud.edge_exact(e).map(|e| e.curve) else {
            continue;
        };
        ends.push(end.origin);
        for way in [axis, scale(axis, -1.0)] {
            let met = base.face_hits_by_ray(end.origin, way)?.into_iter().filter(|h| faces.contains(&h.face)).map(|h| h.point);
            ends.extend(met.filter(|p| stud.nearest_face(vec3(*p)).is_some_and(|(off, _)| off <= crate::weld_build::TOUCH)));
        }
    }
    if ends.is_empty() {
        return Err(StudRefusal::NotRound("side face"));
    }
    let off = |p: [f64; 3]| round_under(base, face, p).map(|(round, ..)| (len(sub(p, round.centre)) - round.radius).abs());
    let near = ends.into_iter().filter_map(|p| Some((off(p).ok()?, p))).min_by(|a, b| a.0.total_cmp(&b.0));
    near.map(|(_, p)| p).ok_or(StudRefusal::FootOffFace)
}

/// The collar from radius `r` out to `ro` and `h` high about the unit axis `a` at `at`, its profile
/// drawn along the unit `u` square to it; its walls run on `deep` under `at`.
fn collar_body(at: [f64; 3], [a, u]: [[f64; 3]; 2], [r, ro, h]: [f64; 3], deep: f64) -> Result<Body> {
    let p = |rho: f64, z: f64| add(add(at, scale(u, rho)), scale(a, z));
    let mut profile = vec![line(p(r, -deep), p(ro, -deep))];
    if deep > 0.0 {
        profile.push(line(p(ro, -deep), p(ro, 0.0)));
    }
    profile.extend(collar_profile(p, [r, ro, h])?);
    profile.push(line(p(r, h), p(r, -deep)));
    Ok(profiles::revolve_curves(&profile, at, a, TAU, true, None)?)
}

/// The outside of a collar `h` high from the radius `r` out to `ro`, from its toe up, in the profile plane `p` places a
/// radius and a height in.
fn collar_profile(p: impl Fn(f64, f64) -> [f64; 3], [r, ro, h]: [f64; 3]) -> Result<Vec<Curve>> {
    // the arc's middle: the circle through the toe and the top, centred on the face (meeting it
    // square) where the collar is narrower than high, else on the stud's side line
    let w = ro - r;
    let mid = if w < h {
        let c = (ro * ro - r * r - h * h) / (2.0 * w);
        let radius = ro - c;
        (c + (radius * radius - h * h / 4.0).sqrt(), h / 2.0)
    } else {
        let k = (h * h - w * w) / (2.0 * h);
        let radius = h - k;
        (r + w / 2.0, k + (radius * radius - w * w / 4.0).sqrt())
    };
    let arc = curve::arc_through([p(ro, 0.0), p(mid.0, mid.1), p(r, h)])?;
    Ok(profiles::curve_pieces(&arc, [0.0, 1.0])?)
}

/// The stud weld on the stud whose foot is circular edge `edge` of `stud`, standing on record face
/// `face` of `base`, with `collar` (`None` opens [`proposed_collar`] for `process`). The tolerances
/// are the stud rows of [`crate::weld_tolerance`] in `settings`' standard at `level`, with the user's
/// own values (Q135, Q190). Both bodies are read, never changed.
///
/// # Errors
/// [`StudRefusal::NotRound`] for an edge that is not a circle, [`StudRefusal::FaceNotFlat`] for a face neither
/// flat nor round, [`StudRefusal::FaceTooTight`] for a round one that curves away under the collar,
/// [`StudRefusal::OffFace`] for a foot standing off the face by the collar's height or more,
/// [`StudRefusal::CollarPastEdge`] for a collar reaching past the face's edge,
/// [`StudRefusal::FootOffFace`] for a foot outside the face's outline; those of
/// [`stud_weld`] otherwise.
pub fn stud_site_from_edge(
    stud: &Body,
    edge: usize,
    base: &Body,
    face: usize,
    process: StudProcess,
    collar: Option<StudCollar>,
    settings: &WeldSettings,
    level: Level,
) -> Result<Stud> {
    let Some(RecordCurve::Circle { frame, radius }) = stud.edge_exact(edge).map(|e| e.curve) else {
        return Err(StudRefusal::NotRound("edge"));
    };
    let axis = cross(frame.x_axis, frame.y_axis);
    // (a weld-on part with a hole up its middle has nothing melted there)
    let bore = if settings.on_part.is_some() { bore(stud, edge, frame.origin, radius)? } else { 0.0 };
    on_face(base, face, frame.origin, axis, Shape::Round { diameter: 2.0 * radius, bore }, process, collar, settings, level)
}

/// The width of the hole in the middle of a round foot, the flat face inside its rim `edge` of `radius` about `middle`; 0
/// where it has none.
fn bore(stud: &Body, edge: usize, middle: [f64; 3], radius: f64) -> Result<f64> {
    let mut wide = 0.0_f64;
    for face in beside(stud, edge) {
        if stud.face_plane_normal(face)?.is_none() {
            continue;
        }
        for (_, at, r) in circles(stud, &[face])? {
            if len(sub(at, middle)) <= crate::weld_build::TOUCH && r < radius {
                wide = wide.max(2.0 * r);
            }
        }
    }
    Ok(wide)
}

/// The faces of `body` beside `edge`.
fn beside(body: &Body, edge: usize) -> Vec<usize> {
    body.edge_faces_and_points().get(edge).map(|(faces, _)| faces.iter().map(|&f| f as usize).collect()).unwrap_or_default()
}

/// The round edges of `faces` of `body`: each with its middle and radius.
fn circles(body: &Body, faces: &[usize]) -> Result<Vec<(usize, [f64; 3], f64)>> {
    let circle = |e: usize| match body.edge_exact(e).map(|exact| exact.curve) {
        Some(RecordCurve::Circle { frame, radius }) => Some((e, frame.origin, radius)),
        _ => None,
    };
    Ok(body.rim_edges(faces)?.into_iter().filter_map(circle).collect())
}

/// The weld of the weld-on part `settings` tell of (W207) whose foot has straight sides, a tab's or a nut's, its corners
/// sharp or rounded, or two sides with arcs about its middle between them ([`Oval`]),
/// `edge` of `part` a side or a rounding, standing on record face `face` of `base`; as
/// [`stud_site_from_edge`] otherwise.
///
/// # Errors
/// [`StudRefusal::NeedsFlat`] on a round face, [`StudRefusal::FootShape`] for a foot with other sides than straight ones,
/// or that turns inwards; those of [`stud_site_from_edge`] otherwise.
pub(crate) fn part_site_from_side(
    part: &Body,
    edge: usize,
    base: &Body,
    face: usize,
    process: StudProcess,
    settings: &WeldSettings,
    level: Level,
) -> Result<Stud> {
    let n = base.face_plane_normal(face)?.ok_or(StudRefusal::NeedsFlat)?.value;
    // its foot: of the flat faces beside the edge the one that looks at the base, not the wall that rises there
    let mut foot: Option<(f64, usize, [f64; 3])> = None;
    for f in beside(part, edge) {
        if let Some(out) = part.face_plane_normal(f)? {
            let looks = dot(out.value, n);
            if looks < -FRAC_1_SQRT_2 && foot.is_none_or(|(least, ..)| looks < least) {
                foot = Some((looks, f, out.value));
            }
        }
    }
    let (_, foot, down) = foot.ok_or(StudRefusal::FootShape)?;
    let (mut sides, mut arcs, mut picked, mut on_arc) = (Vec::new(), Vec::new(), None, None);
    let tab = settings.on_part.as_ref().is_some_and(|part| part.what == OnPartWhat::Tab);
    // (the middles of the sides its bends rise from)
    let mut bends: Vec<[f64; 3]> = Vec::new();
    for e in part.rim_edges(&[foot])? {
        // (its other loops, a bore's rim, are no part of the outline)
        // (its ends, not its curve's: that one may be longer or shorter than the edge)
        if let Some(line) = part.edge_line(e) {
            let [start, end]: [[f64; 3]; 2] = [line.start.into(), line.end.into()];
            if e == edge {
                picked = Some(sides.len());
            }
            sides.push([start, end]);
            if tab {
                for f in beside(part, e) {
                    if part.face_plane_normal(f)?.is_none() {
                        bends.push(scale(add(start, end), 0.5));
                    }
                }
            }
        } else if let Some(arc) = edge_circle(part, e) {
            let ends: [[f64; 3]; 2] = [arc.start.into(), arc.end.into()];
            if e == edge {
                on_arc = Some(ends[0]);
            }
            arcs.push((ends, arc.center.into()));
        }
    }
    // (a tab stands on the round disc under its foot)
    if sides.is_empty() {
        return stud_site_from_edge(part, edge, base, face, process, None, settings, level);
    }
    let axis = scale(down, -1.0);
    let tol = profiles::zone_tolerance()?;
    // (a rounding picked: the side it starts from)
    let touches = |p: [f64; 3]| sides.iter().position(|side: &[[f64; 3]; 2]| side.iter().any(|q| len(sub(*q, p)) <= tol));
    let first = picked.or_else(|| on_arc.and_then(touches)).ok_or(StudRefusal::FootShape)?;
    if let Some(oval) = Oval::read(&sides, &arcs, first, tol) {
        return on_face(base, face, oval.middle, axis, Shape::Oval(oval), process, None, settings, level);
    }
    let outline = FootOutline::rounded(&sides, &arcs, first, axis, tol).ok_or(StudRefusal::FootShape)?;
    let bare = |side: &FootSide| bends.iter().any(|at| len(sub(*at, scale(add(side.ends[0], side.ends[1]), 0.5))) <= tol);
    let bare: Vec<bool> = outline.sides().ok_or(StudRefusal::FootShape)?.iter().map(bare).collect();
    on_face(base, face, outline.middle, axis, Shape::Straight(&outline, &bare), process, None, settings, level)
}

/// The stud weld on the stud whose round side is record face `side` of `stud`, standing on record
/// face `face` of `base`, square to it where that is flat; as [`stud_site_from_edge`] otherwise.
///
/// # Errors
/// [`StudRefusal::NotRound`] for a side face that is not a cylinder, [`StudRefusal::NotSquare`] for
/// a stud not square to the face; those of [`stud_site_from_edge`] otherwise.
pub fn stud_site_from_side(
    stud: &Body,
    side: usize,
    base: &Body,
    face: usize,
    process: StudProcess,
    collar: Option<StudCollar>,
    settings: &WeldSettings,
    level: Level,
) -> Result<Stud> {
    let Some(Surface::Cylinder { frame, radius }) = stud.face_exact(side).map(|f| f.surface) else {
        return Err(StudRefusal::NotRound("side face"));
    };
    let axis = cross(frame.x_axis, frame.y_axis);
    // (any other face told as by the foot edge, not to pick that edge: B26-14)
    if base.face_plane_normal(face)?.is_none() {
        let foot = foot_on_round(stud, side, base, face, axis)?;
        return on_face(base, face, foot, axis, Shape::Round { diameter: 2.0 * radius, bore: 0.0 }, process, collar, settings, level);
    }
    // the foot: the side face's round end nearest the face, where the stud really ends
    let mut foot: Option<(f64, [f64; 3])> = None;
    for e in stud.rim_edges(&[side])? {
        let Some(RecordCurve::Circle { frame: end, .. }) = stud.edge_exact(e).map(|e| e.curve) else {
            continue;
        };
        let Some(meet) = base.face_square_level(face, vec3(axis), vec3(end.origin))? else {
            return Err(StudRefusal::NotSquare);
        };
        if foot.is_none_or(|(level, _)| meet.level.abs() < level) {
            foot = Some((meet.level.abs(), end.origin));
        }
    }
    let Some((_, foot)) = foot else {
        return Err(StudRefusal::NotRound("side face"));
    };
    on_face(base, face, foot, axis, Shape::Round { diameter: 2.0 * radius, bore: 0.0 }, process, collar, settings, level)
}

/// The stud weld of a stud of `diameter` at `point` on record face `face` of `base`, with no stud
/// modelled; as [`stud_site_from_edge`] otherwise.
///
/// # Errors
/// Those of [`stud_site_from_edge`].
pub fn stud_site_at_point(
    base: &Body,
    face: usize,
    point: [f64; 3],
    diameter: f64,
    process: StudProcess,
    collar: Option<StudCollar>,
    settings: &WeldSettings,
    level: Level,
) -> Result<Stud> {
    let axis = match base.face_plane_normal(face)? {
        Some(n) => n.value,
        None => round_under(base, face, point)?.1,
    };
    on_face(base, face, point, axis, Shape::Round { diameter, bore: 0.0 }, process, collar, settings, level)
}

/// The hole of the flat face `face` of `base` that `middle` lies in, the smallest where several rims go round it (a
/// washer's outer one does too): its edges, and how far it reaches from `middle`.
fn hole_round(base: &Body, face: usize, middle: [f64; 3], tol: f64) -> Result<Option<(Vec<usize>, f64)>> {
    let rims = circles(base, &[face])?;
    let round = rims.iter().filter(|(_, at, r)| len(sub(middle, *at)) < *r).min_by(|a, b| a.2.total_cmp(&b.2));
    let Some(&(_, centre, radius)) = round else { return Ok(None) };
    let own = |(e, at, r): &(usize, [f64; 3], f64)| (len(sub(*at, centre)) <= tol && (r - radius).abs() <= tol).then_some(*e);
    Ok(Some((rims.iter().filter_map(own).collect(), len(sub(middle, centre)) + radius)))
}

/// The widest hole of the flat face `face` of `base` that lies wholly under the foot `oval` about `foot`, but not about its middle: its
/// edges, and the way from it to that middle.
fn hole_aside(base: &Body, face: usize, foot: [f64; 3], oval: &Oval, tol: f64) -> Result<Option<(Vec<usize>, [f64; 3])>> {
    let (half, reach) = (len(oval.out), len(add(oval.out, oval.along)));
    let rims = circles(base, &[face])?;
    // (within the arcs of its ends, and within its straight sides)
    let covered = |(_, at, r): &&(usize, [f64; 3], f64)| {
        let off = sub(foot, *at);
        len(off) > tol && len(off) + r <= reach + tol && dot(off, oval.out).abs() / half + r <= half + tol
    };
    let Some(&(_, centre, radius)) = rims.iter().filter(covered).max_by(|a, b| a.2.total_cmp(&b.2)) else { return Ok(None) };
    let own = |(e, at, r): &(usize, [f64; 3], f64)| (len(sub(*at, centre)) <= tol && (r - radius).abs() <= tol).then_some(*e);
    Ok(Some((rims.iter().filter_map(own).collect(), sub(foot, centre))))
}

/// The way from `foot`, square to the unit axis `a`, to the place clicked beside it on the face it stands on (`area`), or
/// any way where none is: where the first of the spots melted under a round foot lies.
fn towards_click(settings: &WeldSettings, foot: [f64; 3], a: [f64; 3]) -> Result<[f64; 3]> {
    let clicks = settings.picks.get("area").into_iter().flatten().filter_map(|pick| pick.face);
    let near = clicks.map(|p| sub(p, foot)).min_by(|p, q| len(*p).total_cmp(&len(*q)));
    if let Some(way) = near
        && let Ok([_, u]) = affine::orthonormal_axes(a, way)
    {
        return Ok(u);
    }
    let [_, u] = affine::orthonormal_axes(a, [1.0, 0.0, 0.0]).or_else(|_| affine::orthonormal_axes(a, [0.0, 1.0, 0.0]))?;
    Ok(u)
}

/// The stud weld of a stud whose foot of `shape` has its middle at `at` and axis `axis`, on record face
/// `face` of `base`. A weld-on part's looks as its settings say ([`OnPart`]).
fn on_face(
    base: &Body,
    face: usize,
    at: [f64; 3],
    axis: [f64; 3],
    shape: Shape<'_>,
    process: StudProcess,
    collar: Option<StudCollar>,
    settings: &WeldSettings,
    level: Level,
) -> Result<Stud> {
    let diameter = shape.diameter();
    if !positive(diameter) {
        return bad("a stud diameter that is not finite and positive");
    }
    let tol = profiles::zone_tolerance()?;
    let part: Option<&OnPart> = settings.on_part.as_ref();
    let under = part.and_then(|part| part.under);
    let collar = collar.or_else(|| match part.map_or(Outside::Usual, |part| part.outside) {
        Outside::Usual => Some(proposed_collar(diameter, process)),
        Outside::Collar([outer, height]) => Some(StudCollar { outer, height }),
        Outside::Ring([wide, height]) => Some(StudCollar { outer: diameter + 2.0 * wide, height }),
        Outside::None => None,
    });
    if collar.is_some() && matches!(shape, Shape::Oval(_)) {
        return Err(StudRefusal::FootShape);
    }
    // how far the weld reaches up from the face: with nothing outside, what is melted there
    let reach = match (collar, under) {
        (Some(collar), _) => collar.height,
        (None, Some(Under::Layer(thick) | Under::Spots(crate::weld::MeltedSpots { size: [_, thick], .. }))) => thick / 2.0,
        (None, None) => return bad("a weld-on part's weld with nothing outside its foot and nothing melted under it"),
    };
    let sizes = Sizes { t: diameter, reach: Some(reach), ..Sizes::default() };
    let band = |d: Deviation| settings.tolerance(Joint::Stud, d, sizes, level);
    let silent = |d: Deviation| band(d).map_or(tol, |b| b.silent.max(tol));
    // the face lies `above` from the foot along its normal n: below it (negative) the foot stands off
    let (n, above, round) = if let Some(n) = base.face_plane_normal(face)? {
        let Some(square) = base.face_square_level(face, vec3(n.value), vec3(at))? else {
            return Err(StudRefusal::FaceNotFlat);
        };
        (n.value, square.level, None)
    } else {
        let (round, n, faces) = round_under(base, face, at)?;
        let above = (round.radius - len(sub(at, round.centre))) * dot(round.way, n);
        (n, above, Some((round, faces)))
    };
    let mut notices = Vec::new();
    let gap = -above;
    if gap >= reach {
        return Err(StudRefusal::OffFace { gap, by: gap - reach + tol });
    }
    if gap > silent(Deviation::Gap) {
        notices.push(StudNotice::Gap { by: gap });
    }
    if above > silent(Deviation::Overlap) {
        notices.push(StudNotice::Sunk { by: above });
    }
    let [a, _] = affine::orthonormal_axes(axis, [1.0, 0.0, 0.0]).or_else(|_| affine::orthonormal_axes(axis, [0.0, 1.0, 0.0]))?;
    let [n, _] = affine::orthonormal_axes(n, [1.0, 0.0, 0.0]).or_else(|_| affine::orthonormal_axes(n, [0.0, 1.0, 0.0]))?;
    // the stud's axis out of the face, and how far it leans
    let along = affine::distance_along([0.0; 3], n, a);
    let a = if along < 0.0 { scale(a, -1.0) } else { a };
    let lean = along.abs().min(1.0).det_acos().to_degrees();
    if lean > band(Deviation::Tilt).map_or(0.0, |b| b.silent) {
        notices.push(StudNotice::Tilted { degrees: lean });
    }
    // the collar stays on the face: its outer radius within the face's edge
    let foot = add(at, scale(n, above));
    // the foot within the face's outline: straight down onto it, the face is met first (a round one has its normal there)
    let over = add(foot, scale(n, 10.0 * tol));
    let on_it = |p: [f64; 3]| -> Result<bool> { Ok(base.face_hits_by_ray(p, scale(n, -1.0))?.first().is_some_and(|h| h.face == face)) };
    let mut hole: (Vec<usize>, f64) = (Vec::new(), 0.0);
    // (one projection is that of a nut with its thread at one end and the projection at the other: its hole lies off its middle)
    let aside = match (shape, under) {
        (Shape::Oval(oval), Some(Under::Spots(spots))) if spots.count == 1 && round.is_none() => hole_aside(base, face, foot, &oval, tol)?,
        _ => None,
    };
    if let Some((edges, _)) = &aside {
        hole.0.clone_from(edges);
    } else if round.is_none() && !on_it(over)? {
        // (a nut stands over the hole in its sheet, and so does a screw put through it)
        let holed = part.is_some_and(|part| matches!(part.what, OnPartWhat::Nut | OnPartWhat::Screw));
        let found = if holed { hole_round(base, face, foot, tol)? } else { None };
        hole = found.ok_or(StudRefusal::FootOffFace)?;
        if hole.1 + tol >= shape.inner() {
            return Err(StudRefusal::HoleTooWide { hole: 2.0 * hole.1, foot: 2.0 * shape.inner() });
        }
    }
    let mut rim = match &round {
        Some((_, faces)) => base.rim_edges(faces)?,
        None => base.rim_edges(&[face])?,
    };
    rim.retain(|e| !hole.0.contains(e));
    // how far the weld stands out from the foot
    let wide = collar.map_or(0.0, |collar| (collar.outer - diameter) / 2.0);
    let slack = silent(Deviation::Toe);
    let room = |p: [f64; 3], needs: f64| -> Result<()> {
        match base.closest_to_point(&[], &rim, p)? {
            Some(edge) if needs > edge.distance + slack => Err(StudRefusal::CollarPastEdge { fits: 2.0 * edge.distance }),
            _ => Ok(()),
        }
    };
    let corner_on_it = |corner: [f64; 3]| -> Result<()> {
        // (just inside the corner, which may lie on the very edge of the face)
        if !on_it(add(add(corner, scale(sub(foot, corner), 1e-3)), scale(n, 10.0 * tol)))? {
            return Err(StudRefusal::FootOffFace);
        }
        room(corner, wide)
    };
    // (a foot with straight sides, on the face)
    let mut outline: Option<FootOutline> = None;
    match shape {
        Shape::Round { .. } => room(foot, collar.map_or(diameter, |collar| collar.outer) / 2.0)?,
        Shape::Straight(there, _) => {
            room(foot, there.inner + wide)?;
            let corners: Vec<[f64; 3]> = there.corners.iter().map(|p| add(*p, scale(n, above))).collect();
            let tips = there.tips().ok_or(StudRefusal::FootShape)?;
            for corner in tips.iter().map(|p| add(*p, scale(n, above))) {
                corner_on_it(corner)?;
            }
            outline = Some(FootOutline { corners, up: a, middle: foot, ..there.clone() });
        }
        Shape::Oval(oval) => {
            room(foot, shape.inner())?;
            for corner in oval.corners(foot) {
                corner_on_it(corner)?;
            }
            // an edge may still cut off an end between its corners: its place nearest the middle then lies within the foot
            if room(foot, diameter / 2.0).is_err() {
                for &edge in &rim {
                    let Some(near) = base.closest_to_point(&[], &[edge], foot)? else { continue };
                    let between = dot(sub(near.to, foot), oval.out).abs() < dot(oval.out, oval.out);
                    if between && diameter / 2.0 > near.distance + slack {
                        return Err(StudRefusal::CollarPastEdge { fits: 2.0 * near.distance });
                    }
                }
            }
        }
    }
    let shape = match (&outline, shape) {
        (Some(outline), Shape::Straight(_, bare)) => Shape::Straight(outline, bare),
        _ => shape,
    };
    let (body, melted) = match (&round, collar) {
        (Some((round, _)), Some(collar)) if outline.is_none() => (on_round(&StudWeld { at: foot, axis: a, diameter, collar }, round, n)?, 0.0),
        (Some(_), _) => return Err(StudRefusal::NeedsFlat),
        (None, Some(collar)) if outline.is_none() && under.is_none() => (stud_weld(&StudWeld { at: foot, axis: a, diameter, collar })?, 0.0),
        (None, _) => {
            if let Some(collar) = collar {
                checked(&StudWeld { at: foot, axis: a, diameter, collar })?;
            }
            // the first spot under the first corner or a round end, or on the side clicked
            let u = match (outline.as_ref().and_then(|outline| outline.corners.first()), shape) {
                (Some(corner), _) => affine::orthonormal_axes(a, sub(*corner, foot))?[1],
                (None, Shape::Oval(oval)) => affine::orthonormal_axes(a, aside.as_ref().map_or(oval.along, |(_, way)| *way))?[1],
                (None, _) => towards_click(settings, foot, a)?,
            };
            let v = affine::apply_point(&affine::rotation([0.0; 3], a, FRAC_PI_2)?, u);
            FootWeld { at: foot, axes: [a, u, v], shape, collar, under, hole: hole.1 }.body()?
        }
    };
    if part.is_some() && round.is_none() {
        notices.push(StudNotice::Foot { at: foot, down: scale(n, -1.0), inner: shape.inner(), outer: diameter / 2.0, melted });
    }
    Ok(Stud { body, diameter, notices })
}

/// `a × b`. shortcut: plain arithmetic in the app, as the seam's `len` is; the record frame's
/// normal, not a kernel call. Move to the kernel if a reviewer asks.
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn vec3(p: [f64; 3]) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}

fn line(start: [f64; 3], end: [f64; 3]) -> Curve {
    Curve::Line { start, end }
}

#[cfg(test)]
#[path = "weld_stud_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
