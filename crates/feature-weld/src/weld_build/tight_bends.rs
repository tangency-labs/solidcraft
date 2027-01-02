//! A fillet round the inside of a bend tighter than its leg is long (#24180 W351; a sheet's own size is
//! longer than most bends' radius). A bead swept round such a bend folds, so the kernel's refuses it.
//! Between the bend's wall and its axis the bead keeps its whole section; the beads of the walls beside
//! it run on past the axis, where they meet in a sharp line, as they do in a square corner.

use cad_geom::plate_layout::clip_half_plane;
use cad_geom::track::Track;
use solidcraft_kernel::api::{Region2, Vec2};
use solidcraft_kernel::bead::End;
use solidcraft_kernel::{Body, BoolOp, EdgeCurveKind, extrude_planar_regions};

use super::corners::{Meeting, number};
use super::{
    FilletFace, FilletPick, FilletSize, Ring, StraightCorner, TOUCH, all_touch, around_picks, arr, cross, direct, dot, end_shapes, far_pick,
    fillet_faces, fillet_in_passes, fillet_joints, fillet_size, joint_faces, picked, ring_at, ring_foot, straight_corner, straight_section, vadd,
    vscale, vunit, with_far_corner,
};
use crate::weld::WeldSettings;
use crate::weld_fillet::Fillet;

/// The share of its leg at which a toe is asked whether it lies on its part, as
/// [`super::quick_fillet`] asks it.
const ASKED_AT: f64 = 0.98;
/// The places along a bend its toes are asked at.
const PLACES: u32 = 8;

/// A bend standing square on a flat face.
pub(super) struct Bend {
    pub(super) ring: Ring,
    /// From where to where the parts meet round it (angles from the ring's `y`).
    pub(super) arc: [f64; 2],
    /// Its parts, the flat face's first.
    pub(super) on: [usize; 2],
}

impl Bend {
    /// The legs of `size` on the flat face and up the bend.
    pub(super) fn legs(&self, size: FilletSize, face: FilletFace) -> [f64; 2] {
        let dip = if let FilletFace::Concave { depth } = face { depth } else { 0.0 };
        match size {
            FilletSize::Legs(legs) if self.ring.flat == 0 => legs,
            FilletSize::Legs([up, across]) => [across, up],
            FilletSize::Throat(a) => [(a + dip) * std::f64::consts::SQRT_2; 2],
        }
    }

    fn tight(&self, size: FilletSize, face: FilletFace) -> bool {
        self.legs(size, face)[0] >= self.ring.radius
    }

    /// Places along its foot between two angles, each with the way out from its axis there.
    pub(super) fn feet(&self, [from, to]: [f64; 2]) -> Vec<([f64; 3], [f64; 3])> {
        let ring = &self.ring;
        let inset = (super::PULL_IN[0] / ring.radius).min(0.1 * (to - from));
        (0..=PLACES)
            .map(|k| from + inset + (to - from - 2.0 * inset) * f64::from(k) / f64::from(PLACES))
            .map(|t| ring_foot(ring.centre, ring.radius, ring.y, ring.z, t))
            .collect()
    }
}

/// The bend whose inside `pick` names, read off the one edge there. `None` for any other joint, a hole
/// right round among them.
/// shortcut: none either where an opening cuts the bend; upgrade when a bead longer in the leg than such
/// a bend's radius is asked for.
fn bend(pick: &FilletPick, parts: &[(&str, &Body)]) -> Option<Bend> {
    bend_at(pick, parts).filter(|bend| bend.ring.out < 0.0)
}

/// [`bend`], or the one whose outside `pick` names.
pub(super) fn bend_at(pick: &FilletPick, parts: &[(&str, &Body)]) -> Option<Bend> {
    let (pair, on) = joint_faces(pick, parts)?;
    let ring = ring_at(pair, on, parts)?;
    let round = Track::OnFlat { centre: ring.centre, n: ring.n, y: ring.y, radius: ring.radius };
    let mut arc: Option<[f64; 2]> = None;
    for (part, face, _) in on {
        let body = parts[part].1;
        for (e, (faces, points)) in body.edge_faces_and_points().into_iter().enumerate() {
            if !faces.contains(&(face as u32)) || matches!(body.edge_curve_kind(e), EdgeCurveKind::Line) {
                continue;
            }
            let places: Vec<[f64; 3]> = points.into_iter().map(|p| round.place(arr(p))).collect();
            if places.len() < 3 || places.iter().any(|[_, across, off]| across.abs() > TOUCH || off.abs() > TOUCH) {
                continue;
            }
            let (Some(first), Some(middle), Some(last)) = (places.first(), places.get(places.len() / 2), places.last()) else { continue };
            let after = |t: f64| (t - first[0]).rem_euclid(std::f64::consts::TAU);
            let found = if after(middle[0]) <= after(last[0]) {
                [first[0], first[0] + after(last[0])]
            } else {
                [last[0], last[0] + std::f64::consts::TAU - after(last[0])]
            };
            // (the edge of the other part along the same arc)
            let same = |[a, b]: [f64; 2]| (round_apart(a, found[0]) + (b - a - (found[1] - found[0])).abs()) * ring.radius <= TOUCH;
            if arc.is_some_and(|arc| !same(arc)) {
                return None;
            }
            arc = arc.or(Some(found));
        }
    }
    let arc = arc.filter(|[a, b]| (b - a) * ring.radius > TOUCH && b - a < std::f64::consts::TAU - 1e-6)?;
    let flat = ring.flat;
    Some(Bend { ring, arc, on: [on[flat].0, on[1 - flat].0] })
}

/// How far two angles are apart, the short way round.
fn round_apart(a: f64, b: f64) -> f64 {
    let far = (a - b).rem_euclid(std::f64::consts::TAU);
    far.min(std::f64::consts::TAU - far)
}

/// The length of the inside of the bend `pick` names, where the leg of `size` reaches its axis.
pub(super) fn length(pick: &FilletPick, parts: &[(&str, &Body)], size: FilletSize, face: FilletFace) -> Option<f64> {
    bend(pick, parts).filter(|bend| bend.tight(size, face)).map(|Bend { ring, arc: [a, b], .. }| (b - a) * ring.radius)
}

/// The bead of `size` round the inside of the bend `pick` names, where its leg reaches the bend's axis:
/// its section up to there, turned. `None` for any other joint, and where a leg runs off its part.
pub(super) fn turned(pick: &FilletPick, parts: &[(&str, &Body)], size: FilletSize, face: FilletFace) -> Option<Body> {
    let bend = bend(pick, parts).filter(|bend| bend.tight(size, face))?;
    turned_along(&bend, parts, size, face, bend.arc)
}

/// [`turned`] from the angle `from` to the angle `to` of `bend`.
fn turned_along(bend: &Bend, parts: &[(&str, &Body)], size: FilletSize, face: FilletFace, [from, to]: [f64; 2]) -> Option<Body> {
    let Bend { ring, on: [floor, wall], .. } = bend;
    let [across, up] = bend.legs(size, face);
    let (floor, wall) = (parts[*floor].1, parts[*wall].1);
    let feet = bend.feet([from, to]);
    let below = |far: f64| feet.iter().map(|&(foot, radial)| vadd(foot, vscale(radial, -far))).collect::<Vec<[f64; 3]>>();
    let above = |far: f64| feet.iter().map(|&(foot, _)| vadd(foot, vscale(ring.n, far))).collect::<Vec<[f64; 3]>>();
    // (right beside the bend all along; as far as the bead reaches somewhere: over an opening there it runs on)
    let beside = all_touch(floor, &below(direct::BESIDE)) && all_touch(wall, &above(direct::BESIDE));
    if !beside || !direct::some_touch(floor, &below(ring.radius * ASKED_AT)) || !direct::some_touch(wall, &above(up * ASKED_AT)) {
        return None;
    }
    // the section: x up the axis from the face, y the distance from the axis, cut off there
    let section = straight_section(Vec2::new(0.0, ring.radius), [Vec2::new(0.0, ring.radius - across), Vec2::new(up, ring.radius)], face, None)?;
    let outer = clip_half_plane(&section.outer, Vec2::new(0.0, 0.0), Vec2::new(0.0, -1.0));
    if outer.segs.is_empty() {
        return None;
    }
    direct::turned(ring, &Region2 { outer, holes: Vec::new() }, &[[from, to]], [0.1 * up, 0.9 * ring.radius])
}

/// The beads of `picks` joined where they meet, and how long their path is, where one of them runs round
/// a bend tighter than its leg ([`turned`]). `None` for any other, and where two of them meet round an
/// outside corner (`meeting`), which only one bead over both closes.
pub(super) fn joined(
    picks: &[FilletPick],
    beads: &[&Body],
    meeting: &Meeting,
    parts: &[(&str, &Body)],
    size: FilletSize,
    face: FilletFace,
) -> Option<(Vec<Body>, f64)> {
    if picks.len() != beads.len() {
        return None;
    }
    let round: Vec<Option<f64>> = picks.iter().map(|pick| length(pick, parts, size, face)).collect();
    let is_bend = |i: usize| round.get(i).is_some_and(Option::is_some);
    let meet = |i: usize, j: usize| meeting.corners.contains(&[i.min(j), i.max(j)]);
    // (two walls' beads whose legs just reach the axis meet there in a point)
    let in_a_bend = |&[i, j]: &[usize; 2]| is_bend(i) || is_bend(j) || (0..picks.len()).any(|k| is_bend(k) && meet(i, k) && meet(j, k));
    if !(0..picks.len()).any(is_bend) || !meeting.corners.iter().all(in_a_bend) {
        return None;
    }
    let lengths = picks.iter().zip(beads).zip(&round).map(|((pick, bead), round)| round.or_else(|| straight(pick, bead, parts)));
    let length = lengths.sum::<Option<f64>>()?;
    let of = |bends: bool| beads.iter().enumerate().filter(move |(i, _)| is_bend(*i) == bends).map(|(_, bead)| *bead);
    Some((united(of(false).chain(of(true))), length))
}

/// How far the `bead` made along the straight joint `pick` names runs.
fn straight(pick: &FilletPick, bead: &Body, parts: &[(&str, &Body)]) -> Option<f64> {
    let (_, on) = joint_faces(pick, parts)?;
    let along = vunit(cross(on[0].2, on[1].2))?;
    let places = bead.edge_faces_and_points().into_iter().flat_map(|(_, points)| points).map(|p| dot(arr(p), along));
    let [lo, hi] = places.fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], t| [lo.min(t), hi.max(t)]);
    (hi > lo).then_some(hi - lo)
}

/// The fillet of `picks`, some of them round bends tighter than its leg: the others by `build`, with the
/// bends' beads joined on. `None` where no bend is that tight, where they all are, or one does not build.
pub(super) fn laid(
    picks: &[FilletPick],
    parts: &[(&str, &Body)],
    size: FilletSize,
    face: FilletFace,
    build: impl Fn(&[FilletPick]) -> Option<Fillet>,
) -> Option<Fillet> {
    let round: Vec<Option<f64>> = picks.iter().map(|pick| length(pick, parts, size, face)).collect();
    if round.iter().all(Option::is_none) || round.iter().all(Option::is_some) {
        return None;
    }
    let bends = picks
        .iter()
        .zip(&round)
        .filter(|(_, round)| round.is_some())
        .map(|(pick, _)| turned(pick, parts, size, face))
        .collect::<Option<Vec<Body>>>()?;
    let own: Vec<usize> = (0..picks.len()).filter(|&i| round[i].is_none()).collect();
    let mut fillet = build(&own.iter().map(|&i| picks[i]).collect::<Vec<_>>())?;
    fillet.notices.iter_mut().for_each(|n| number(n, &own));
    fillet.length = fillet.length.map(|length| length + round.iter().flatten().sum::<f64>());
    // (beads that cross inside one body are solids of their own there, which no bend's bead unites with)
    let apart = |bead: &Body| super::crossing_within(bead).unwrap_or_else(|| vec![bead.clone()]);
    let laid: Vec<Body> = std::iter::once(&fillet.body).chain(&fillet.more).flat_map(apart).collect();
    let mut bodies = united(laid.iter().chain(&bends)).into_iter();
    fillet.body = bodies.next()?;
    fillet.more = bodies.collect();
    Some(fillet)
}

/// `beads`, those that meet as one body each. Two the kernel does not unite stay apart.
pub(super) fn united<'b>(beads: impl Iterator<Item = &'b Body>) -> Vec<Body> {
    let mut out: Vec<Body> = Vec::new();
    for bead in beads {
        let mut bead = bead.clone();
        let mut k = 0;
        while let Some(other) = out.get(k) {
            match solidcraft_kernel::boolean(other, &bead, BoolOp::Union) {
                Ok(Some(one)) if one.lumps().is_ok_and(|lumps| lumps.len() == 1) => {
                    out.swap_remove(k);
                    (bead, k) = (one, 0);
                }
                _ => k += 1,
            }
        }
        out.push(bead);
    }
    out
}

/// One joint beside such a bend, or the bend: a bead can be made along any stretch of it.
enum Joint {
    Straight(StraightCorner),
    Round(Bend),
}

/// The joints of a fillet round a bend tighter than its leg, one by one, for its lengths ([`cut_from_whole`]).
pub(super) struct Apart {
    size: FilletSize,
    face: FilletFace,
    /// The straight ones first, as [`joined`] takes them. None where one of them is not read so.
    joints: Vec<Joint>,
    /// The axis of each such bend, where it meets the flat face, and how long the leg is on that face.
    pub(super) bends: Vec<([f64; 3], f64)>,
}

impl Apart {
    /// The joints of `s`, a fillet on one side. `None` for a fillet round no such bend.
    pub(super) fn of(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Self> {
        if !cut_from_whole(s, parts) {
            return None;
        }
        let (size, (face, _)) = (fillet_size(s).ok()?, fillet_faces(s));
        let mut picks = joints(s, parts)?;
        if s.side == "other" && !s.all_around {
            picks = with_far_corner(picks, parts).iter().map(|pick| far_pick(pick, parts)).collect::<Option<Vec<FilletPick>>>()?;
        }
        let tight = |pick: &FilletPick| bend(pick, parts).filter(|bend| bend.tight(size, face));
        let bends = picks.iter().filter_map(tight).map(|bend| (bend.ring.centre, bend.legs(size, face)[0])).collect();
        let read = |pick: &FilletPick| {
            if let Some(bend) = tight(pick) {
                return Some(Joint::Round(bend));
            }
            let (pair, on) = joint_faces(pick, parts)?;
            straight_corner(pair, on, parts, size, face, None, false).map(Joint::Straight)
        };
        // (a root fused deeper is only on the whole bead)
        let all: Option<Vec<Joint>> = if s.size.contains_key("s") { None } else { picks.iter().map(read).collect() };
        let mut joints = all.unwrap_or_default();
        joints.sort_by_key(|joint| matches!(joint, Joint::Round(_)));
        Some(Self { size, face, joints, bends })
    }

    /// The start, the middle and the end of each joint, on its root.
    pub(super) fn places(&self) -> Vec<[[f64; 3]; 3]> {
        let of = |joint: &Joint| match joint {
            Joint::Straight(c) => [c.from, 0.5 * (c.from + c.to), c.to].map(|t| vadd(c.root, vscale(c.along, t))),
            Joint::Round(Bend { ring, arc: [a, b], .. }) => [*a, 0.5 * (a + b), *b].map(|t| ring_foot(ring.centre, ring.radius, ring.y, ring.z, t).0),
        };
        self.joints.iter().map(of).collect()
    }

    /// The bead along joint `k`, square ended, `from` and `to` as shares of the joint's length.
    pub(super) fn bead(&self, parts: &[(&str, &Body)], k: usize, [from, to]: [f64; 2]) -> Option<Body> {
        match self.joints.get(k)? {
            Joint::Straight(c) => {
                let at = |t: f64| c.from + t * (c.to - c.from);
                extrude_planar_regions(&c.frame, std::slice::from_ref(&c.region), at(from), at(to)).ok()
            }
            Joint::Round(bend) => {
                let [a, b] = bend.arc;
                turned_along(bend, parts, self.size, self.face, [from, to].map(|t| a + t * (b - a)))
            }
        }
    }
}

/// The joints the fillet `s` is laid on, its arrow side's.
fn joints(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Vec<FilletPick>> {
    let around = if s.all_around { around_picks(s, parts) } else { None };
    around.or_else(|| Some(fillet_joints(&picked(s, "line", parts).ok()?, parts).0))
}

/// Whether the fillet `s` runs round the inside of a bend tighter than its leg on its arrow side: a bead whose
/// section is swept round it folds over itself there.
pub(super) fn named(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    let (Ok(size), (face, _)) = (fillet_size(s), fillet_faces(s)) else { return false };
    joints(s, parts).is_some_and(|picks| picks.iter().any(|pick| length(pick, parts, size, face).is_some()))
}

/// Whether the lengths (From/To, intermittent) of the fillet `s` are cut out of its whole bead because that
/// runs round a bend tighter than its leg ([`joined`], [`laid`]): laid on their own the kernel sweeps them
/// round the bend, with legs no longer than its radius, on the straight walls too (W487). Made of its joints'
/// own beads where those are read ([`Apart`]). Not where the whole bead is swept as well: shaped ends, a face
/// on each half, passes.
pub(super) fn cut_from_whole(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    let (Ok(size), (face, None)) = (fillet_size(s), fillet_faces(s)) else { return false };
    let square = end_shapes(s) == [End::Square; 2] && s.sections.iter().all(|one| one.ends.is_none() && one.last_end.is_none());
    if s.weld_type != "fillet" || s.blend_toes || !square || fillet_in_passes(s) {
        return false;
    }
    let Some(picks) = joints(s, parts) else { return false };
    let (near, far) = (s.both_sides || s.side != "other", s.both_sides || s.side == "other");
    let tight = |pick: &FilletPick| length(pick, parts, size, face).is_some();
    picks.iter().any(|pick| (near && tight(pick)) || (far && far_pick(pick, parts).is_some_and(|behind| tight(&behind))))
}

/// The shares of `size` at which a bead can still be swept round every bend of `picks`, for lengths of one
/// (From/To, intermittent), which the kernel lays: its leg as long as the tightest one's radius, and a
/// little under it. Empty where the size asked is no longer than that.
/// shortcut: shaped ends and a face on each half round such a bend are that much smaller; upgrade when their
/// bead is laid whole too ([`cut_from_whole`]).
pub(super) fn swept(picks: &[FilletPick], parts: &[(&str, &Body)], size: FilletSize, face: FilletFace) -> Vec<f64> {
    let share = |pick: &FilletPick| {
        let bend = bend(pick, parts)?;
        let leg = bend.legs(size, face)[0];
        (leg > bend.ring.radius).then_some(bend.ring.radius / leg)
    };
    picks.iter().filter_map(share).reduce(f64::min).into_iter().flat_map(|k| [k, 0.98 * k]).collect()
}
