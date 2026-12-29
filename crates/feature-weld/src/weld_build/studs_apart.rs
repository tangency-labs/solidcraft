//! Studs stand apart (w831, #24180: "Two welds can't sit in the same place"): where a stud's foot is, read
//! from its collar, whether two feet overlap, and a weld's studs without the ones over a stud before them.

use solidcraft_kernel::{Body, EdgeCurveKind, FaceSurface, face_surface, profiles};

use super::lengths::RUNS_ON;
use super::{BuiltWeld, TOUCH, WeldNotice, arr, dot, vadd, vsub};
use crate::weld_rolled::Round;
use crate::weld_seam::{len, scale};
use crate::weld_stud::StudNotice;

/// A stud's foot: its middle on the face, its radius, and the unit way into the face. One with straight sides, a tab's or a
/// nut's, has the radius of the circle within it, so that two side by side do not count as one over the other.
pub(super) struct Foot {
    at: [f64; 3],
    radius: f64,
    /// How far it reaches at most: to its corners.
    reach: f64,
    down: [f64; 3],
    /// On a round face, round which the studs beside it stand another way.
    round: bool,
}

/// The feet of the studs of `built`, one for each of its bodies in their order: a weld-on part's as told of it
/// ([`StudNotice::Foot`]: a nut's melted spots do not show it), any other stud's read from its collar.
pub(super) fn feet(built: &BuiltWeld) -> Vec<Option<Foot>> {
    let told = built.notices.iter().filter_map(told_foot);
    if told.clone().count() == built.bodies.len() { told.map(Some).collect() } else { built.bodies.iter().map(foot).collect() }
}

/// The foot `notice` tells of.
fn told_foot(notice: &WeldNotice) -> Option<Foot> {
    let WeldNotice::Stud(StudNotice::Foot { at, down, inner, outer, .. }) = *notice else { return None };
    Some(Foot { at, radius: inner, reach: outer, down, round: false })
}

/// The foot of the stud inside `collar`: the inner circle of the ring on the plate, its one flat face, or the widest where
/// a layer melted under the foot has flat faces too.
fn foot(collar: &Body) -> Option<Foot> {
    let circles = |f: usize| -> Vec<([f64; 3], f64)> {
        let circle = |e: usize| match collar.edge_curve_kind(e) {
            EdgeCurveKind::Circle { center, radius, .. } => Some((arr(center), radius)),
            _ => None,
        };
        collar.rim_edges(&[f]).unwrap_or_default().into_iter().filter_map(circle).collect()
    };
    let flat = |f: usize| if collar.planar_face(f).is_some() { Some((f, circles(f))) } else { None };
    let wide = |rims: &[([f64; 3], f64)]| rims.iter().map(|rim| rim.1).fold(0.0, f64::max);
    let flats = (0..collar.face_count()).filter_map(flat);
    let Some((ring, rims)) = flats.max_by(|a, b| wide(&a.1).total_cmp(&wide(&b.1))) else { return round_foot(collar) };
    let down = collar.face_plane_normal(ring).ok()??.value;
    rims.into_iter().min_by(|a, b| a.1.total_cmp(&b.1)).map(|(at, radius)| Foot { at, radius, reach: radius, down, round: false })
}

/// [`foot`] of a collar on a round face: its bore is its thinnest cylinder, the face under it the widest. The foot is
/// where the bore's line meets that face; of a stud that leans, the middle of the collar's top.
fn round_foot(collar: &Body) -> Option<Foot> {
    let round = |f: usize| if let Some(FaceSurface::Cylinder { radius, .. }) = face_surface(collar, f) { Some((radius, f)) } else { None };
    let skins: Vec<(f64, usize)> = (0..collar.face_count()).filter_map(round).collect();
    let (radius, bore) = skins.iter().copied().min_by(|a, b| a.0.total_cmp(&b.0))?;
    let (_, under) = skins.iter().copied().max_by(|a, b| a.0.total_cmp(&b.0))?;
    let rims = collar.rim_edges(&[bore]).ok()?;
    let circle = |e: usize| if let EdgeCurveKind::Circle { center, .. } = collar.edge_curve_kind(e) { Some(arr(center)) } else { None };
    let top = rims.iter().find_map(|&e| circle(e))?;
    let Some(FaceSurface::Cylinder { axis, .. }) = face_surface(collar, bore) else { return None };
    let axis: [f64; 3] = axis.vec().into();
    let edges = collar.edge_faces_and_points();
    let points = rims.iter().filter_map(|&e| edges.get(e)).flat_map(|(_, points)| points.iter().map(|p| dot(vsub(arr(*p), top), axis)));
    let down = scale(axis, points.max_by(|a, b| a.abs().total_cmp(&b.abs()))?.signum());
    let on = Round::at(collar, under, top, down, TOUCH).map(|face| vadd(face.centre, scale(face.way, face.radius)));
    Some(Foot { at: on.unwrap_or(top), radius, reach: radius, down, round: true })
}

impl Foot {
    /// The foot as one of a row: its middle, the way into the face, and its diameter.
    pub(super) fn place(&self) -> ([f64; 3], [f64; 3], f64) {
        (self.at, self.down, 2.0 * self.radius)
    }

    /// How far (mm) this foot and `other` lie over one another. None where they only touch, and for studs
    /// that do not stand the same way (within [`RUNS_ON`]; on round faces, a quarter turn), as on two sides of a plate.
    pub(super) fn over(&self, other: &Self) -> Option<f64> {
        let by = self.radius + other.radius - len(vsub(self.at, other.at));
        let touch = profiles::zone_tolerance().unwrap_or_default();
        let same = if self.round && other.round { 0.0 } else { RUNS_ON };
        (dot(self.down, other.down) > same && by > touch).then_some(by)
    }
}

impl Foot {
    /// Whether a click at `p` is on this foot or on the stud standing on it, not below the face.
    pub(super) fn holds(&self, p: [f64; 3]) -> bool {
        let (off, reach) = (vsub(p, self.at), self.reach + TOUCH);
        let below = dot(off, self.down);
        below <= TOUCH && dot(off, off) - below * below <= reach * reach
    }
}

/// The studs of one weld as laid, a collar each, without the ones whose foot would overlap that of a stud
/// laid before: each is told, with the stud there.
pub(super) fn apart(built: BuiltWeld) -> BuiltWeld {
    let left_out = |n: &WeldNotice| if let WeldNotice::StudLeftOut { stud, .. } = n { Some(*stud) } else { None };
    // (the numbers of the studs that are there: one left out before has no collar)
    let gone: Vec<u32> = built.notices.iter().filter_map(left_out).collect();
    let numbers = (1u32..).filter(|n| !gone.contains(n));
    let mut told = built.notices.into_iter();
    let mut kept = BuiltWeld { bodies: Vec::new(), notices: Vec::new() };
    let (mut feet, mut over): (Vec<(u32, Foot)>, Vec<WeldNotice>) = (Vec::new(), Vec::new());
    for (number, collar) in numbers.zip(built.bodies) {
        // what is told of a stud ends with its size
        let mut own = Vec::new();
        for notice in told.by_ref() {
            let last = matches!(notice, WeldNotice::Stud(StudNotice::Size { .. }));
            own.push(notice);
            if last {
                break;
            }
        }
        let here = own.iter().find_map(told_foot).or_else(|| foot(&collar));
        let there = here.as_ref().and_then(|foot| feet.iter().find_map(|(n, other)| Some((*n, foot.over(other)?))));
        if let Some((there, by)) = there {
            let why = format!("stud {there} is already here, and their feet would overlap by {by:.2} mm");
            over.push(WeldNotice::StudLeftOut { stud: number, why });
            own.retain(|notice| !matches!(notice, WeldNotice::Stud(_)));
        } else {
            feet.extend(here.map(|foot| (number, foot)));
            kept.bodies.push(collar);
        }
        kept.notices.extend(own);
    }
    kept.notices.extend(told.chain(over));
    kept
}
