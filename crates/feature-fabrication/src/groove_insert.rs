//! Whether a square-ended grooving insert goes into a groove turned into a shaft ([`Checked`]):
//! which faces are read, the material a shank meets and the words of a refusal. The groove and
//! the room in it are [`cad_geom::turned_groove`]'s, off the exact section of the shaft's own
//! faces; the reach of the material is the kernel's ([`solidcraft_kernel::axis_reach`]).

use std::collections::BTreeSet;

use crate::machinability::{Skin, skin_of};
use cad_geom::prelude::*;
use cad_geom::turned_groove::Piece;
pub use cad_geom::turned_groove::{Groove, InsertFit, NoGroove, ShankFit, Shoulder, SideRoom, WidthFit};
use cad_geom::{about_line, circle_points};
use cad_values::{Plane, Seg2, Vec3};
use solidcraft_kernel::{AxialPiece, Body, CommonAxis, KernelError, Result, affine, guard};

/// Most faces of one shaft's profile.
const MAX_FACES: usize = 4096;

/// How far the direction given may lean from the shaft's own axis (the sine of the angle), and
/// how far from it the point given may lie (mm).
const SAME_AXIS: (f64, f64) = (1e-6, 1e-4);

/// Said of a pick that is on no groove, such as the shaft's end.
const NO_FLOOR: &str = "no round floor is reached from the picked face: pick the groove's floor or one of its shoulders";

/// The shank that holds the insert: as a square block `width` along the axis, in line with the
/// insert's middle, that starts `behind` its cutting edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shank {
    /// Its size along the axis (mm).
    pub width: f64,
    /// How far its front lies behind the cutting edge (mm).
    pub behind: f64,
}

/// The insert to check: `width` wide, its middle `offset` along the axis from the groove's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Insert {
    /// Its cutting width (mm).
    pub width: f64,
    /// How far along the axis it stands from the middle of the groove (mm).
    pub offset: f64,
    /// What holds it, when known.
    pub shank: Option<Shank>,
}

/// The radius the shaft's material reaches out to under a tool, anywhere round the axis.
#[derive(Clone, Debug, PartialEq)]
pub enum Reach {
    /// The radius (mm).
    Radius(f64),
    /// Not found, and why.
    Unknown(String),
}

/// A shank's room, and the material it was found against.
#[derive(Clone, Debug, PartialEq)]
pub struct ShankChecked {
    /// The room, where the reach is known.
    pub fit: Option<ShankFit>,
    /// The material under the shank.
    pub reach: Reach,
    /// The material under it all the way, as [`Checked::way`]: none where the insert has no room
    /// to move.
    pub way: Option<Reach>,
}

/// A groove of a shaft and an insert in it.
#[derive(Clone, Debug, PartialEq)]
pub struct Checked {
    /// A point on the shaft's axis.
    pub origin: Vec3,
    /// The axis, a unit vector.
    pub axis: Vec3,
    /// The groove, along the axis from `origin`.
    pub groove: Groove,
    /// The faces of each shoulder, by index, and a point on it level with the pick round the axis.
    pub shoulders: [(Vec<usize>, Vec3); 2],
    /// The insert's room at the root.
    pub insert: InsertFit,
    /// The material under the insert, where it clears both shoulders and both corners: more than
    /// the root's radius is material in its way in ([`Groove::above_root`]).
    pub under_insert: Option<Reach>,
    /// The material over the whole of the floor that the insert passes as it moves from the one
    /// shoulder's corner to the other's ([`Groove::flat`]): none where it has no room to move.
    pub way: Option<Reach>,
    /// The shank's room, where there is one.
    pub shank: Option<ShankChecked>,
}

/// A shoulder of the groove found, and the insert's room beside it.
#[derive(Clone, Copy, Debug)]
pub struct Side<'a> {
    /// The shoulder.
    pub shoulder: &'a Shoulder,
    /// Its faces, by index.
    pub faces: &'a [usize],
    /// A point on it.
    pub point: Vec3,
    /// The insert's room.
    pub room: SideRoom,
}

impl Checked {
    /// The place `level` along the shaft's axis.
    #[must_use]
    pub fn on_axis(&self, level: f64) -> Vec3 {
        about_line::place(self.origin, self.axis, level)
    }

    /// Both shoulders, in order along the axis.
    #[must_use]
    pub fn sides(&self) -> [Side<'_>; 2] {
        let [low, high] = &self.groove.shoulders;
        let [(low_faces, low_point), (high_faces, high_point)] = &self.shoulders;
        let [low_room, high_room] = self.insert.room;
        [
            Side { shoulder: low, faces: low_faces, point: *low_point, room: low_room },
            Side { shoulder: high, faces: high_faces, point: *high_point, room: high_room },
        ]
    }
}

fn invalid(reason: &str) -> KernelError {
    KernelError::Invalid(format!("groove insert: {reason}"))
}

/// The axis of the shaft that `face` of `body` belongs to, as a face turned about it, a point on
/// it and its unit direction. A shoulder takes the axis of a round face beside it. `given` picks
/// the axis, and which way it runs.
fn shaft_axis(body: &Body, face: usize, given: Option<(Vec3, Vec3)>) -> Result<(usize, Vec3, Vec3)> {
    let same = |a: (Vec3, Vec3), b: (Vec3, Vec3)| about_line::same_line(a, b, SAME_AXIS.0, SAME_AXIS.1);
    let about = |faces: &[(&Body, usize)]| -> Result<Option<(Vec3, Vec3)>> {
        Ok(match solidcraft_kernel::common_axis(faces)? {
            CommonAxis::About { origin, axis, .. } => Some((origin.into(), axis.into())),
            _ => None,
        })
    };
    let mut found: Vec<(usize, Vec3, Vec3)> = about(&[(body, face)])?.map(|(o, d)| (face, o, d)).into_iter().collect();
    if found.is_empty() {
        for beside in solidcraft_kernel::face_neighbours(body, face) {
            if let Some(line) = about(&[(body, face), (body, beside)])?
                && !found.iter().any(|(_, o, d)| same((*o, *d), line))
            {
                found.push((beside, line.0, line.1));
            }
        }
    }
    let Some(given) = given else {
        return match found.as_slice() {
            [(by, origin, axis)] => Ok((*by, *origin, Vec3::from(affine::canonical_axis_direction((*axis).into())))),
            [] => Err(invalid("the picked face is not turned about an axis: pick the groove's floor or one of its shoulders")),
            _ => Err(invalid("the picked face has round faces about several axes beside it: give the shaft's axis")),
        };
    };
    found
        .iter()
        .find_map(|(by, o, d)| about_line::told_as((*o, *d), given, SAME_AXIS.0, SAME_AXIS.1).map(|(origin, axis)| (*by, origin, axis)))
        .ok_or_else(|| invalid("the picked face is not turned about the given axis"))
}

/// The pieces of `body`'s profile in the half plane `half` (x along the axis, y away from it)
/// that join up with `face`, each with its face: the sections of the faces turned about the axis
/// of `round`, from face to neighbouring face.
fn profile(body: &Body, face: usize, round: usize, half: &Plane) -> Result<Vec<(usize, Piece)>> {
    let mut pieces = Vec::new();
    let mut seen = BTreeSet::from([face]);
    let mut waiting = vec![face];
    while let Some(face) = waiting.pop() {
        if !matches!(solidcraft_kernel::common_axis(&[(body, round), (body, face)])?, CommonAxis::About { .. }) {
            continue;
        }
        let section = solidcraft_kernel::revolved_face_section(body, face, half)?.unwrap_or_default();
        let before = pieces.len();
        let slack = slack(body, face);
        pieces.extend(section.iter().filter_map(|p| piece(p, half)).map(|seg| (face, Piece { seg, slack })));
        if pieces.len() == before {
            continue;
        }
        waiting.extend(solidcraft_kernel::face_neighbours(body, face).into_iter().filter(|n| seen.insert(*n)));
        if seen.len() > MAX_FACES {
            return Err(invalid("a shaft of more than 4096 faces"));
        }
    }
    Ok(pieces)
}

/// How far `face` may stand from the edges it shares with its neighbours: an imported body's may
/// stand further from one than the body's own tolerance, and its edge says so.
fn slack(body: &Body, face: usize) -> f64 {
    solidcraft_kernel::face_edge_indices(body, face).into_iter().filter_map(|edge| body.edge_tolerance(edge)).fold(body.tolerance(), f64::max)
}

/// A piece of a section in the coordinates of `half`; `None` for one that lies on the other side
/// of the axis or reaches over it, and for a whole circle.
fn piece(p: &AxialPiece, half: &Plane) -> Option<Seg2> {
    let at = |p: [f64; 3]| half.to_local(Vec3::from(p));
    let seg = match *p {
        AxialPiece::Line { start, end } => Seg2::Line { a: at(start), b: at(end) },
        AxialPiece::Arc { centre, start, end } => circle_points::arc_about(at(centre), at(start), at(end))?,
        AxialPiece::Circle { .. } => return None,
    };
    (seg.start().y >= 0.0 && seg.end().y >= 0.0).then_some(seg)
}

/// How far `body` reaches from the axis between the two places `span` along it from `origin`.
fn reach(body: &Body, origin: Vec3, axis: Vec3, span: [f64; 2]) -> Reach {
    match solidcraft_kernel::axis_reach(origin, axis, span, body) {
        Ok(Some(radius)) => Reach::Radius(radius),
        Ok(None) => Reach::Unknown("a face of the shaft can't be measured from its axis".into()),
        Err(e) => Reach::Unknown(e.to_string()),
    }
}

/// Whether `insert` goes into the groove that the point `at` on face `face` of `body` is in, the
/// shaft turned about `axis` (a point and a direction; the face's own when not given).
///
/// # Errors
/// [`KernelError::Invalid`] for a mesh body, a face that is not a floor or a shoulder of a groove
/// round a shaft, or not one about `axis`; the kernel's own failure to read the faces.
pub fn check(body: &Body, face: usize, at: Vec3, axis: Option<(Vec3, Vec3)>, insert: &Insert) -> Result<Checked> {
    body.brep_query("a groove insert check", || guard("groove insert", || checked(body, face, at, axis, insert)))
}

fn checked(body: &Body, face: usize, at: Vec3, axis: Option<(Vec3, Vec3)>, insert: &Insert) -> Result<Checked> {
    let (round, origin, axis) = shaft_axis(body, face, axis)?;
    let half = about_line::half_plane(at, origin, axis).ok_or_else(|| invalid("the picked point lies on the axis"))?;
    let (faces, pieces): (Vec<usize>, Vec<Piece>) = profile(body, face, round, &half)?.into_iter().unzip();
    let local = half.to_local(at);
    let picked = faces
        .iter()
        .zip(&pieces)
        .enumerate()
        .filter(|(_, (f, _))| **f == face)
        .map(|(i, (_, piece))| (i, piece.seg.distance_to(local)))
        .min_by(|(_, a), (_, b)| a.total_cmp(b))
        .map(|(i, _)| i)
        .ok_or_else(|| invalid(NO_FLOOR))?;
    let groove = Groove::of_profile(&pieces, picked).map_err(|none| {
        invalid(match none {
            NoGroove::NoFloor => NO_FLOOR,
            NoGroove::Open { .. } => "the picked floor has no shoulder square to the axis on both sides: pick a groove between two shoulders",
        })
    })?;
    // A land left standing in a bore has the same profile with the material outside it.
    let floor = faces.get(groove.floor).and_then(|f| skin_of(&body.face_exact(*f)?.surface, body.face_sense(*f)?));
    if !matches!(floor, Some(Skin::Cylinder { sign, .. }) if sign > 0.0) {
        return Err(invalid("the picked face is not round the outside of a shaft: grooves in a bore are not checked"));
    }
    let faces_of = |s: &[usize]| -> Vec<usize> { s.iter().filter_map(|i| faces.get(*i).copied()).collect() };
    let [low, high] = &groove.shoulders;
    let point = |s: &Shoulder| half.to_world(groove.on_shoulder(s));
    let fit = groove.insert(insert.width, insert.offset);
    let along = |width: f64| (fit.travel > 0.0).then(|| reach(body, origin, axis, groove.swept(insert.width, width)));
    let way = along(insert.width);
    let under_insert = fit.clears().then(|| match &way {
        // Nothing over any of the floor: nothing over the part the insert stands on.
        Some(Reach::Radius(radius)) if !groove.above_root(*radius) => Reach::Radius(*radius),
        _ => reach(body, origin, axis, fit.span),
    });
    let shank = insert.shank.map(|shank| {
        let reach = reach(body, origin, axis, groove.span(shank.width, insert.offset));
        let fit = match &reach {
            Reach::Radius(radius) => Some(groove.shank(*radius, shank.behind)),
            Reach::Unknown(_) => None,
        };
        ShankChecked { fit, reach, way: along(shank.width) }
    });
    let shoulders = [low, high].map(|s| (faces_of(&s.pieces), point(s)));
    Ok(Checked { origin, axis, shoulders, insert: fit, under_insert, way, shank, groove })
}
