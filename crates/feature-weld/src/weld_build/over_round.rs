//! A fillet whose leg runs off a flat face onto the rounding along its edge (a rolled angle's toe, a box
//! section, a plate's rounded edge; W359): the leg goes on round it at the size asked, its toe where a
//! straight leg that long from the root ends on the round, as the kernel's bead lays it. The section is
//! exact, so the bead is a prism, with its lengths and its ends' shapes.
//!
//! The longest leg is the one whose face still clears the rounding; past it the bead is built at that
//! size (a concave face at the depth that clears it) and the user is told.
//!
//! shortcut: no blended toes (a run-out would graze the rounding) and no opening in the joint; upgrade
//! when one is asked for by a rounded edge.

use cad_geom::det::DetMath;
use cad_geom::rounded_line::{Reached, RoundedLine, both_ends, halfway};
use solidcraft_kernel::api::{Loop2, Region2, Vec2, Vec3};
use solidcraft_kernel::bead::End;
use solidcraft_kernel::{Body, FaceSurface, face_surface};

use super::{
    BuiltWeld, END_FIT, Result, StraightCorner, TOUCH, WeldBuildRefusal, WeldNotice, arr, direct, dot, faced_section, foot, joint_faces,
    leg_room, root_arc, sections_told, start_pick, straight_corner, vadd, vscale, vsub, vunit,
};
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_fillet::{FilletFace, FilletPick, FilletSize, Row};
use crate::weld_tolerance::{Deviation, Family, Level};

type P3 = [f64; 3];

/// How much under the longest leg, or the deepest face, that clears the rounding a bead is built.
const UNDER: f64 = 0.98;

/// A straight corner of two flat faces, one of them at least ending on a rounding all along the joint.
struct Rounded {
    /// The corner itself, from legs that hardly leave it: its frame, its root and how long it is.
    c: StraightCorner,
    /// Its two faces: each its part, its place there and its normal.
    on: [(usize, usize, P3); 2],
    /// The two legs' lines in the section.
    lines: [RoundedLine; 2],
    /// The cosine of half the angle between the legs.
    half: f64,
}

/// A bead that fits a [`Rounded`] corner.
struct Fit {
    size: FilletSize,
    face: FilletFace,
    /// The share of the size kept (1 where only a concave face is laid less deep).
    share: f64,
    ends: [Reached; 2],
    /// What the user is told where it is not the bead asked for.
    told: Vec<WeldNotice>,
}

fn dip(face: FilletFace) -> f64 {
    if let FilletFace::Concave { depth } = face { depth } else { 0.0 }
}

pub(super) fn scaled(size: FilletSize, k: f64) -> FilletSize {
    match size {
        FilletSize::Legs(legs) => FilletSize::Legs(legs.map(|leg| k * leg)),
        FilletSize::Throat(a) => FilletSize::Throat(k * a),
    }
}

impl Rounded {
    fn of(pick: &FilletPick, parts: &[(&str, &Body)]) -> Option<Self> {
        let (pair, on) = joint_faces(pick, parts)?;
        if on.iter().any(|&(part, face, _)| parts[part].1.planar_face(face).is_none()) {
            return None;
        }
        let c = straight_corner(pair, on, parts, FilletSize::Legs([2.0 * TOUCH; 2]), FilletFace::Flat, None, false).filter(|c| c.runs.len() == 1)?;
        let (x, y) = (arr(c.frame.x), arr(c.frame.y));
        let flat = |v: P3| Vec2::new(dot(v, x), dot(v, y));
        let ways = [x, vunit(c.toes[1])?];
        let round = |i: usize| rounding(parts[on[i].0].1, (on[i].1, on[i].2), [c.root, c.along], ways[i], [c.from, c.to]);
        let rounds = [round(0), round(1)];
        if rounds.iter().all(Option::is_none) {
            return None;
        }
        let line = |i: usize| {
            let (way, out) = (flat(ways[i]), flat(on[i].2));
            rounds[i].map_or(RoundedLine::straight(way, out), |[flat, radius, turn]| RoundedLine { way, out, flat, radius, turn })
        };
        let lines = [line(0), line(1)];
        let half = Some(((1.0 + dot(ways[0], ways[1])) / 2.0).max(0.0).sqrt()).filter(|h| *h > 1e-6)?;
        Some(Self { c, on, lines, half })
    }

    fn legs(&self, size: FilletSize, face: FilletFace) -> [f64; 2] {
        match size {
            FilletSize::Legs(legs) => legs,
            // (a concave face dips towards the root: a throat's legs are that much longer)
            FilletSize::Throat(a) => [(a + dip(face)) / self.half; 2],
        }
    }

    /// Where the legs of `size` end, where the face between them clears both parts.
    fn ends(&self, size: FilletSize, face: FilletFace) -> Option<[Reached; 2]> {
        both_ends(&self.lines, self.legs(size, face), dip(face))
    }

    /// The bead asked for, or the largest whose legs stay on their parts ([`leg_room`]: a plate too narrow in
    /// front of a rounded toe, W487) and whose face clears the rounding ([`Self::clearing`]). `None` where
    /// neither leg runs onto one.
    fn fit(&self, pick: &FilletPick, parts: &[(&str, &Body)], size: FilletSize, face: FilletFace) -> Option<Fit> {
        let asked = self.legs(size, face);
        let Some(room) = leg_room(pick, parts, size, face).filter(|room| room.asked - room.fits > TOUCH) else {
            return self.clearing(pick, parts, size, face, asked);
        };
        let mut fit = self.clearing(pick, parts, scaled(size, room.share), face, asked)?;
        if fit.share >= 1.0 {
            let part = parts[room.part].0.to_owned();
            fit.told.push(WeldNotice::LegCapped { part, rising: room.rising, asked: room.asked, legs: room.fits });
        }
        fit.share *= room.share;
        Some(fit)
    }

    /// The bead of `size`, or the largest whose face clears the rounding: the concave face less deep, else
    /// a smaller size, told against the legs `asked`. `None` where neither leg runs onto one.
    fn clearing(&self, pick: &FilletPick, parts: &[(&str, &Body)], size: FilletSize, face: FilletFace, asked: [f64; 2]) -> Option<Fit> {
        if self.lines.iter().zip(self.legs(size, face)).all(|(line, leg)| leg <= line.flat) {
            return None;
        }
        if let Some(ends) = self.ends(size, face) {
            return Some(Fit { size, face, share: 1.0, ends, told: Vec::new() });
        }
        if let FilletFace::Concave { depth } = face {
            let shallower = |k: f64| FilletFace::Concave { depth: k * depth };
            if let Some(k) = most(|k| self.ends(size, shallower(k)).is_some()) {
                let (face, laid) = (shallower(k), k * depth);
                let told = format!(
                    "A concave face {depth:.2} mm deep does not clear the rounded edge its leg runs onto: it is laid {laid:.2} mm deep, \
                     the most that fits."
                );
                return Some(Fit { size, face, share: 1.0, ends: self.ends(size, face)?, told: vec![WeldNotice::Curved(told)] });
            }
        }
        let share = most(|k| self.ends(scaled(size, k), face).is_some())?;
        let size = scaled(size, share);
        let legs = self.legs(size, face);
        // (of two rounded faces, the one with the longer leg is named)
        let past = |i: usize| if asked[i] > self.lines[i].flat { asked[i] } else { 0.0 };
        let i = usize::from(past(1) > past(0));
        let (part, on, _) = self.on[i];
        let rising = foot::rises(pick, parts, (part, on));
        let told = WeldNotice::LegCapped { part: parts[part].0.to_owned(), rising, asked: asked[i], legs: legs[i] };
        Some(Fit { size, face, share, ends: self.ends(size, face)?, told: vec![told] })
    }

    /// The section of `fit`. `None` where a leg's toe lies nowhere on its part (over an opening under a stretch of
    /// it the bead runs on), or the face cannot be built.
    fn section(&self, parts: &[(&str, &Body)], fit: &Fit) -> Option<Region2> {
        let c = &self.c;
        let short = both_ends(&self.lines, self.legs(fit.size, fit.face).map(|leg| 0.98 * leg), 0.0)?;
        const PLACES: u32 = 32;
        let at = |k: u32| c.from + 0.05 + (c.to - c.from - 0.1) * f64::from(k) / f64::from(PLACES);
        let along: Vec<P3> = (0..=PLACES).map(|k| vadd(c.root, vscale(c.along, at(k)))).collect();
        let held = |i: usize| {
            let toe = short[i].at;
            let toe = vadd(vscale(arr(c.frame.x), toe.x), vscale(arr(c.frame.y), toe.y));
            direct::some_touch(parts[self.on[i].0].1, &along.iter().map(|&p| vadd(p, toe)).collect::<Vec<P3>>())
        };
        if !held(0) || !held(1) {
            return None;
        }
        let walls = [self.lines[0].back(&fit.ends[0]), self.lines[1].back(&fit.ends[1])];
        faced_section(Vec2::new(0.0, 0.0), fit.ends.map(|end| end.at), walls, fit.face, None)
    }
}

/// Whether a leg `leg` long along the joint `pick` ends where one of its faces starts to round off: a kernel's
/// refusal naming that leg names no end of the part.
pub(super) fn starts_at(pick: &FilletPick, parts: &[(&str, &Body)], leg: f64) -> bool {
    Rounded::of(pick, parts).is_some_and(|joint| joint.lines.iter().any(|line| (line.flat - leg).abs() <= END_FIT))
}

/// Whether a leg of `size` along the straight corner `pick` ends on a rounding beside one of its faces. `None` where
/// the bead is not laid as asked: a leg has no room, or the face between them does not clear the rounding.
pub(super) fn ends_on_one(pick: &FilletPick, parts: &[(&str, &Body)], size: FilletSize, face: FilletFace) -> Option<bool> {
    if leg_room(pick, parts, size, face).is_some_and(|room| room.asked - room.fits > TOUCH) {
        return None;
    }
    let Some(joint) = Rounded::of(pick, parts) else { return Some(false) };
    joint.ends(size, face)?;
    Some(joint.lines.iter().zip(joint.legs(size, face)).any(|(line, leg)| leg > line.flat))
}

/// The rounding that face `face` (its place in `body` and its normal) runs on into square to the joint
/// through `root` along `along`, all along it from `from` to `to`: how far up `way` it starts, its radius
/// and its turn.
pub(super) fn rounding(body: &Body, (face, n): (usize, P3), [root, along]: [P3; 2], way: P3, [from, to]: [f64; 2]) -> Option<[f64; 3]> {
    let edges = body.edge_faces_and_points();
    let place = |p: Vec3| {
        let w = vsub(arr(p), root);
        [dot(w, along), dot(w, way), dot(w, n)]
    };
    let own = face as u32;
    let found = edges.iter().filter(|(faces, points)| faces.len() == 2 && points.len() >= 2 && faces.contains(&own)).filter_map(|(faces, points)| {
        let at: Vec<[f64; 3]> = points.iter().map(|&p| place(p)).collect();
        let (lo, hi) = at.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| (lo.min(p[0]), hi.max(p[0])));
        let high = at.first()?[1];
        if high <= TOUCH || at.iter().any(|p| (p[1] - high).abs() > TOUCH) || lo > from + TOUCH || hi < to - TOUCH {
            return None;
        }
        let round = *faces.iter().find(|f| **f != own)?;
        let Some(FaceSurface::Cylinder { origin, axis, radius }) = face_surface(body, round as usize) else { return None };
        let [_, flat, under] = place(origin);
        // (tangent to the face where it ends, and falling away from it)
        if dot(arr(axis.vec()), along).abs() < 1.0 - 1e-6 || (flat - high).abs() > TOUCH || (under + radius).abs() > TOUCH {
            return None;
        }
        let rim = edges.iter().filter(|(faces, _)| faces.contains(&round)).flat_map(|(_, points)| points);
        let turn = rim.map(|&p| place(p)).map(|p| (p[1] - flat).det_atan2(p[2] - under)).fold(0.0, f64::max);
        Some([flat, radius, turn])
    });
    found.min_by(|a, b| a[0].total_cmp(&b[0]))
}

/// A little under the largest share up to which `fits` holds. `None` where it holds for none.
pub(super) fn most(fits: impl Fn(f64) -> bool) -> Option<f64> {
    let (mut good, mut bad) = (0.0, 1.0);
    for _ in 0..40 {
        let k = 0.5 * (good + bad);
        if fits(k) {
            good = k;
        } else {
            bad = k;
        }
    }
    (good > 0.01).then_some(UNDER * good)
}

/// The fillet along the joint `pick`, whole and with square ends, where a leg runs onto a rounding: the
/// bead, the share of the size it has and what is told where it is not the one asked. `None` for any
/// other joint.
pub(super) fn quick(pick: &FilletPick, parts: &[(&str, &Body)], size: FilletSize, face: FilletFace) -> Option<(Body, f64, Vec<WeldNotice>)> {
    let _span = solidcraft_profile::span("weld", "fillet_over_round");
    let joint = Rounded::of(pick, parts)?;
    let fit = joint.fit(pick, parts, size, face)?;
    let region = joint.section(parts, &fit)?;
    Some((joint.c.prisms(&region)?, fit.share, fit.told))
}

/// [`quick`]'s bead with the root a penetration `deep` fuses past its corner in one with it
/// ([`super::quick_fused`]).
pub(super) fn quick_rooted(
    pick: &FilletPick,
    parts: &[(&str, &Body)],
    size: FilletSize,
    face: FilletFace,
    deep: f64,
) -> Option<std::result::Result<Body, WeldNotice>> {
    let joint = Rounded::of(pick, parts)?;
    let fit = joint.fit(pick, parts, size, face)?;
    match rooted(joint.section(parts, &fit)?, &fit, deep) {
        Ok(region) => joint.c.prisms(&region).map(Ok),
        Err(why) => Some(Err(why)),
    }
}

/// `fit`'s section `region` with the root a penetration `deep` fuses past the corner
/// ([`super::fused_section`]): the arc from toe to toe in place of both legs, roundings and all.
fn rooted(region: Region2, fit: &Fit, deep: f64) -> std::result::Result<Region2, WeldNotice> {
    use cad_geom::profile::Seg2Geom as _;
    use cad_geom::vec_geom::Vec2Geom as _;
    const NOT_DRAWN: WeldNotice = WeldNotice::PenetrationNotDrawn;
    let corner = Vec2::new(0.0, 0.0);
    let on_toe = |p: Vec2| fit.ends.iter().any(|end| end.at.dist(p) <= 1e-6);
    let mut segs = region.outer.segs;
    let into = segs.iter().position(|s| s.end().dist(corner) <= 1e-6).ok_or(NOT_DRAWN)?;
    let first = (into + 1) % segs.len();
    segs.rotate_left(first);
    // the leg out of the corner, up to its toe, and the leg into it, back to its own
    let out = segs.iter().position(|s| on_toe(s.end())).ok_or(NOT_DRAWN)?;
    let back = segs.iter().rposition(|s| on_toe(s.start())).filter(|back| *back > out).ok_or(NOT_DRAWN)?;
    let (from, to) = (segs[back].start(), segs[out].end());
    let arc = root_arc(from, to, corner, [from, to], fit.face, deep)?;
    let around = segs.drain(out + 1..back).chain([arc]).collect();
    Ok(Region2 { outer: Loop2 { segs: around }, holes: region.holes })
}

/// The fillet along the straight corner `pick` in `row`'s lengths, laid from `start`, or whole, its ends
/// shaped as `ends`, and the start chosen afresh ([`super::fillet_side`]): the kernel's bead has no
/// shaped end with a toe on a rounding (B8-11). `second`: the other side's row. `None` where no leg runs
/// onto a rounding.
#[allow(clippy::too_many_arguments)]
pub(super) fn laid(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    order: &[usize],
    pick: &FilletPick,
    (size, face): (FilletSize, FilletFace),
    level: Level,
    row: Option<&Row>,
    start: Option<(&Body, usize)>,
    ends: [End; 2],
    second: bool,
) -> Option<Result<(BuiltWeld, Option<WeldPick>)>> {
    let _span = solidcraft_profile::span("weld", "fillet_over_round");
    let joint = Rounded::of(pick, parts)?;
    let fit = joint.fit(pick, parts, size, face)?;
    let mut region = joint.section(parts, &fit)?;
    let c = &joint.c;
    // what is told of the joint whichever way it is laid, as a whole bead's
    let told = direct::told(s, parts, pick, &c.prisms(&region)?, fit.size, fit.face, level, 1)?;
    let mut notices: Vec<WeldNotice> = fit.told.clone();
    notices.extend(told.notices.into_iter().chain(told.stops).map(WeldNotice::Fillet));
    let own = s.tolerances.get(Deviation::Concavity.key()).copied();
    let angle = std::f64::consts::PI - dot(joint.on[0].2, joint.on[1].2).clamp(-1.0, 1.0).det_acos();
    let family = Family::of_weld(&s.symbol_standard, s.quality.as_deref());
    notices.extend(crate::weld_fillet::concavity_told(family, level, own, fit.size, fit.face, angle, 1).map(WeldNotice::Fillet));
    let length = c.to - c.from;
    notices.push(WeldNotice::PathLength { length });
    let bodies: Vec<&Body> = order.iter().map(|&i| parts[i].1).collect();
    let line = [c.from, c.to].map(|t| Vec3::from(vadd(c.root, vscale(c.along, t))));
    let mut row_told = Vec::new();
    let placed = match row {
        Some(row) => crate::weld_fillet::row_spans(row, length, 1, &mut row_told),
        None => Ok(Vec::new()),
    };
    notices.extend(row_told.into_iter().map(WeldNotice::Fillet));
    // (whole, with two ends alike: which is the start's does not matter)
    let from_start = |spans| {
        if row.is_none() && ends[0] == ends[1] { Ok((spans, None, line, false)) } else { crate::weld_fillet::from_start(start, &bodies, spans, line) }
    };
    let (spans, chosen, run, turned) = match placed.and_then(from_start) {
        Ok(placed) => placed,
        Err(e) => return Some(Err(WeldBuildRefusal::from(e))),
    };
    if row.is_some() {
        let run = run.map(arr);
        if s.extent.is_some() {
            notices.push(WeldNotice::PathRun { ends: run });
        }
        if s.spans.is_some() {
            notices.push(sections_told(run, crate::weld_fillet::placed_sections(&spans, line, length, turned), second));
        }
    }
    let shapes = if turned { [ends[1], ends[0]] } else { ends };
    let pieces: Vec<([f64; 2], [End; 2])> = match row {
        None => vec![([0.0, 1.0], shapes)],
        Some(_) => spans.iter().filter(|l| !l.skip).map(|l| (l.span, [l.ends[0].unwrap_or(shapes[0]), l.ends[1].unwrap_or(shapes[1])])).collect(),
    };
    if let Some(&deep) = s.size.get("s") {
        // shortcut: no root under shaped ends here; upgrade when one is asked for on a rounded edge
        let square = pieces.iter().all(|(_, ends)| *ends == [End::Square; 2]);
        let made = if square { rooted(region.clone(), &fit, deep) } else { Err(WeldNotice::PenetrationNotDrawn) };
        match made {
            Ok(with_root) => region = with_root,
            Err(why) => notices.push(why),
        }
    }
    // out of the joint, halfway between the legs
    let out = halfway(&fit.ends)?;
    let bead = |([a, b], ends): &([f64; 2], [End; 2])| {
        crate::weld_float::prism_ended(&c.frame, &region, out, [c.from + a * length, c.from + b * length], *ends).ok()
    };
    let beads = pieces.iter().map(bead).collect::<Option<Vec<Body>>>().filter(|beads| !beads.is_empty())?;
    let chosen = chosen.and_then(|st| start_pick(parts, order, st));
    Some(Ok((BuiltWeld { bodies: beads, notices }, chosen)))
}
