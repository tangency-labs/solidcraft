//! A fillet all around a foot on a flat face that the kernel's bead cannot wrap (#24180 W143,
//! AlexanderMech 21 Dec): a side of the standing part leans away over its bead (a brace at a slant,
//! FT09, or a slanted box section), the leg on the flat face runs off it onto a rounded edge (a
//! branch nearly as wide as the tube it stands on, FT08), or its toes are blended.
//!
//! One closed bead a foot, its skin sewn once from the sections all the way round
//! ([`cad_geom::ring_section`]): flat, convex or concave, the toes blended or not. Where a leg runs
//! off the flat face the skin runs straight on down into the part, and that part is cut out of the
//! bead: the toe then lies on the rounded edge.
//!
//! Blended toes round a foot whose walls all stand upright are round, not in strips: the section itself
//! is extruded along each side and turned round each corner, or cut at its mitre, and those pieces sewn
//! ([`rounded`]).
//! shortcut: round a leaning foot a run-out is still laid in flat strips, and told ([`IN_STRIPS`]); upgrade when a face sewn from its outline can be round both ways (`SurfSpec` has none).
//!
//! Some of a foot's edges picked, meeting at such a corner (a channel cut at a slant, #24180 W133):
//! the same bead along them, its two free ends square, tapered or rounded ([`along`], [`ended`]).
//!
//! Its From/To and intermittent lengths are laid by whoever lays them on a bead's path: each foot's
//! closed course is told ([`WeldNotice::PathCourse`], in the bodies' order), and a weld that has
//! them is built whole and says so.

use cad_geom::ring_section::{
    Bend, Corner, Course, Piece, Section, Shape, Side, between, curves, one_sided, outline as section_outline, placed, section,
};
use solidcraft_geom::PlaneGeom as _;
use solidcraft_kernel::api::{Plane, Vec2, Vec3};
use solidcraft_kernel::bead::End;
use solidcraft_kernel::{Body, BoolOp, EdgeSpec, FaceSpec, FaceSurface, PointClass, SurfSpec, sew_touching_traced};
use solidcraft_weld_curved::slack;

use super::clear::Under;
use super::{
    BuiltWeld, FootLoop, Result, TOUCH, WeldBuildRefusal, WeldNotice, arr, cross, dot, face_at, face_surface, fillet_corner, foot_loop, joint_faces,
    on_face, pulled_in, row_not_shown, row_of, to_segment, vadd, vscale, vsub, vunit, walked,
};
use crate::weld::WeldSettings;
use crate::weld_fillet::{FilletFace, FilletPick, FilletSize, FilletWeld, FootJoint, OutsideCorner, OutsideCorners, foot_told};
use crate::weld_tolerance::{Family, Level};

type P3 = [f64; 3];

/// How far (mm) a side's toe may stand back behind its foot before the kernel's bead no longer
/// wraps its corners (that bead's own fit tolerance).
const LEANS_AWAY: f64 = 0.01;
/// How deep under the flat face the skin may run, in turn, over the widest leg on it.
const DEPTHS: [f64; 3] = [0.25, 0.5, 1.0];
/// The shares of a convex or concave face's height tried, in turn: the first that fits.
const SHARES: [f64; 7] = [1.0, 0.8, 0.6, 0.45, 0.3, 0.2, 0.1];
/// Pieces of a rail round a rounded corner, and round a sharp one.
const ROUND_PIECES: usize = 4;
const SHARP_PIECES: usize = 3;

/// Told where blended toes are not laid round ([`rounded`]).
pub(super) const IN_STRIPS: &str =
    "Blended toes: here they are drawn with flat strips, on the sides and at the corners, not as smooth rounds. They run out as far as asked.";

const APART: WeldBuildRefusal = WeldBuildRefusal::NotBuiltYet("one closed bead round this foot");

/// One edge of the foot, walking round it.
struct Run {
    /// Its side face of the standing part, and its two ends.
    face: usize,
    ends: [P3; 2],
    /// Its wall's normal at each end, and the way on there.
    normals: [P3; 2],
    along: [P3; 2],
    /// A rounded corner.
    bend: Option<Bend>,
}

/// A foot as this builder reads it.
struct Foot<'p> {
    post: (usize, &'p Body),
    floor: (usize, &'p Body),
    /// The floor's face, and its normal.
    floor_face: usize,
    m: P3,
    runs: Vec<Run>,
    /// The runs do not close: the first starts and the last ends at no corner.
    open: bool,
    /// How near (mm) the floor's metal a toe on it lies.
    near: f64,
}

impl Foot<'_> {
    /// Whether run `i` is the last of an open row of them.
    fn ends_at(&self, i: usize) -> bool {
        self.open && i + 1 == self.runs.len()
    }
}

/// What is asked of the bead.
struct Ask {
    size: FilletSize,
    bow: f64,
    run_out: Option<f64>,
}

/// What is asked with a share of the face's height.
fn asks(size: FilletSize, face: FilletFace, run_out: Option<f64>) -> impl Fn(f64) -> Ask {
    move |share: f64| Ask {
        size: match (size, face) {
            // (a throat's legs are longer by what a concave face dips)
            (FilletSize::Throat(a), FilletFace::Concave { depth }) => FilletSize::Throat(a + share * depth),
            _ => size,
        },
        bow: match face {
            FilletFace::Flat => 0.0,
            FilletFace::Convex { height } => share * height,
            FilletFace::Concave { depth } => -share * depth,
        },
        run_out,
    }
}

/// One end of a run's skin: the root, the skin's nodes, the points it runs on through past the last
/// node, and the corner's point where the wall ends before the toe does.
#[derive(Clone, Default)]
struct RunEnd {
    root: P3,
    nodes: Vec<P3>,
    over: Vec<P3>,
    wall: Option<P3>,
}

/// The whole skin before it is made.
struct Plan {
    depth: f64,
    ends: Vec<[RunEnd; 2]>,
    /// The corner after each run, where it is sharp.
    corners: Vec<Option<Corner>>,
    straight: bool,
}

/// A face of the skin: a flat one by its outline, or the strip between two rails.
enum Skin {
    Flat(Vec<EdgeSpec>),
    Strip(EdgeSpec, EdgeSpec),
}

/// `size` with its legs on the wall and then the floor, as this builder takes them: turned round where the
/// joints name the floor first.
fn wall_first(size: FilletSize, picks: &[FilletPick], parts: &[(&str, &Body)]) -> FilletSize {
    let FilletSize::Legs([one, two]) = size else { return size };
    let floor = picks.first().is_some_and(|pick| {
        let edge = foot_edge(pick, parts);
        edge.zip(joint_faces(pick, parts)).is_some_and(|(edge, (_, on))| (edge.part, edge.side) != (on[0].0, on[0].1))
    });
    FilletSize::Legs(if floor { [two, one] } else { [one, two] })
}

/// The beads all around the feet of `picks`' joints ([`super::around_picks`]), one closed body a
/// foot. `None` for a weld the kernel's bead wraps (upright sides, every leg on the flat face, plain
/// toes), known from the parts before anything is built, and for one this does not take (an inside
/// corner, a curved floor) or cannot fit (an upright foot by a sharp edge of the part under it: the
/// kernel's bead names the size that fits there). Where a leaning foot's bead does not fit, the size
/// that does is named here.
/// shortcut: no penetration drawn, the outside only; upgrade when a leaning brace with one, or welded
/// inside its hollow too, is asked for.
pub(super) fn around(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    picks: &[FilletPick],
    size: FilletSize,
    face: FilletFace,
    run_out: Option<f64>,
    level: Level,
) -> Option<Result<BuiltWeld>> {
    let size = wall_first(size, picks, parts);
    let feet = feet_of(picks, parts)?;
    let ask = asks(size, face, run_out);
    let needs = |foot: &Foot| {
        let flat = Ask { size, bow: 0.0, run_out: None };
        leans_away(foot, size) || plan(s, foot, &flat, 0.0, None).is_some_and(|p| !on_floor(foot, &p))
    };
    if run_out.is_none() && !feet.iter().any(needs) {
        return None;
    }
    let _span = solidcraft_profile::span("weld", "fillet_round_foot");
    let built = all(s, parts, &feet, &ask, face, level);
    if built.is_ok() || run_out.is_some() {
        return Some(built);
    }
    // an upright foot goes on to the kernel's bead, a leaning one is laid at the size that fits
    let leans = |foot: &Foot, n: P3| legs(n, foot.m, size).is_some_and(|(up, [wall, _])| wall * lean(up, n, foot.m) < -LEANS_AWAY);
    let own = feet.iter().any(|foot| foot.runs.iter().flat_map(|run| run.normals).any(|n| leans(foot, n)));
    own.then(|| built.map_err(|why| smaller(s, &feet, size).unwrap_or(why)))
}

/// The feet `picks`' joints go all around, each once. `None` where a foot is not read ([`read`]) or has
/// a side that is no joint of the weld.
fn feet_of<'p>(picks: &[FilletPick], parts: &[(&str, &'p Body)]) -> Option<Vec<Foot<'p>>> {
    let mut feet: Vec<FootLoop> = Vec::new();
    let mut taken = Vec::new();
    // (whichever face comes first: the picks are in the order clicked, the foot's joints wall first)
    let key = |pick: &FilletPick| {
        joint_faces(pick, parts).map(|(_, on)| {
            let mut key = on.map(|(part, face, _)| (part, face));
            key.sort_unstable();
            key
        })
    };
    for pick in picks {
        if !taken.contains(&key(pick)) {
            let foot = foot_loop(pick, parts)?;
            // (an opening through the part: its walls are no joints of the weld, the bead stops at it)
            if foot.picks.iter().any(|p| !picks.iter().any(|q| key(q) == key(p))) {
                return None;
            }
            taken.extend(foot.picks.iter().map(&key));
            feet.push(foot);
        }
    }
    feet.iter().map(|f| read(f.part, f.m, walked(f)?, parts)).collect()
}

/// Whether the fillet of `s` goes round a rounded corner of a foot that leans, and is this builder's: all
/// around it (ticked, or the edges picked close the loop themselves), or along a row of its edges that fits.
/// Its rounded corners cut the floor in ellipses, which sent it to the curved builder, whose legs are a
/// square corner's on every side: half the throat asked where the wall leans away 45 degrees (B17-12). A
/// leaning round tube has no flat side, and stays that builder's.
pub(super) fn leans(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    leaning(s, parts).unwrap_or(false)
}

fn leaning(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<bool> {
    let (face, second) = super::fillet_faces(s);
    if s.weld_type != "fillet" || s.side == "other" || second.is_some() {
        return None;
    }
    let size = super::fillet_size(s).ok()?;
    let sided = |foot: &Foot, size: FilletSize| foot.runs.iter().any(|run| run.bend.is_none()) && leans_away(foot, size);
    if s.all_around || super::fillet_picks_closed(s, parts) {
        let picks = super::around_feet(s, parts).filter(|feet| !feet.open)?.picks;
        let size = wall_first(size, &picks, parts);
        return Some(feet_of(&picks, parts)?.iter().any(|foot| sided(foot, size)));
    }
    // (as [`along`] is asked)
    if s.blend_toes || s.size.contains_key("s") || super::end_shapes(s) != [End::Square; 2] {
        return None;
    }
    let line = super::picked(s, "line", parts).ok()?;
    let picks = super::fillet_joints(&line, parts).0;
    if !super::corners::under_leaning_walls(&picks, parts) {
        return None;
    }
    let size = wall_first(size, &picks, parts);
    let ask = asks(size, face, None);
    let (feet, _) = rows(&picks, parts, size, &ask)?;
    let rounded = |foot: &Foot| foot.runs.iter().any(|run| run.bend.is_some());
    let shares = if ask(1.0).bow == 0.0 { &SHARES[..1] } else { &SHARES[..] };
    let fits = |foot: &Foot| shares.iter().any(|&k| fitted(s, foot, &ask(k)).is_some());
    Some(feet.iter().any(|foot| rounded(foot) && sided(foot, size)) && feet.iter().all(fits))
}

/// Whether the fillet `s` goes all around an upright foot with a leg that ends on a rounded edge this builder's skin
/// does not come down on, its corners all rounded: run straight on under the flat face it misses the rounding (a 5 beside 2 mm of flat and an
/// edge of r8, B17-6). The kernel's bead round corners takes no toe on a rounding either (`NoToeAtLeg`), so the ring is
/// the curved builder's (W647).
pub(super) fn misses_the_round(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    round_missed(s, parts).unwrap_or(false)
}

fn round_missed(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<bool> {
    if !s.all_around && !super::fillet_picks_closed(s, parts) {
        return None;
    }
    let (face, None) = super::fillet_faces(s) else { return None };
    let size = super::fillet_size(s).ok()?;
    let picks = super::around_feet(s, parts).filter(|feet| !feet.open)?.picks;
    let mut over = false;
    for pick in &picks {
        // (a rounded corner's legs lie between those of the sides beside it)
        let (_, on) = joint_faces(pick, parts)?;
        if on.iter().all(|&(part, side, _)| parts[part].1.planar_face(side).is_some()) {
            over |= super::over_round::ends_on_one(pick, parts, size, face)?;
        }
    }
    // (that builder has the first leg up the wall, whichever part was clicked first)
    if !over || wall_first(size, &picks, parts) != size {
        return None;
    }
    let feet = feet_of(&picks, parts)?;
    // (nor round a sharp corner: that builder's piece there stands on one face, and the legs beside it lie on two)
    let sharp = |foot: &Foot| {
        let out = |n: P3| vunit(vsub(n, vscale(foot.m, dot(n, foot.m))));
        let next = foot.runs.iter().cycle().skip(1);
        foot.runs.iter().zip(next).any(|(p, q)| out(p.normals[1]).zip(out(q.normals[0])).is_none_or(|(a, b)| dot(a, b) < 1.0 - 1e-6))
    };
    if feet.iter().any(|foot| leans_away(foot, size) || sharp(foot)) {
        return None;
    }
    let ask = asks(size, face, None, None);
    let shares = if ask(1.0).bow == 0.0 { &SHARES[..1] } else { &SHARES[..] };
    let fits = |foot: &Foot| shares.iter().any(|&k| fitted(s, foot, &ask(k)).is_some());
    Some(!feet.iter().all(fits))
}

/// The refusal naming the size that fits round all of `feet`, a flat bead's, for the weld to be laid
/// at (as the kernel's bead names it), of unequal legs the longer one's. `None` where the size asked
/// fits, and where none does.
fn smaller(s: &WeldSettings, feet: &[Foot], size: FilletSize) -> Option<WeldBuildRefusal> {
    let (key, asked) = match size {
        FilletSize::Throat(a) => ("a", a),
        FilletSize::Legs([wall, wide]) => ("z", wall.max(wide)),
    };
    let at = |by: f64| {
        let size = match size {
            FilletSize::Throat(_) => FilletSize::Throat(by),
            FilletSize::Legs(legs) => FilletSize::Legs(legs.map(|leg| leg * by / asked)),
        };
        Ask { size, bow: 0.0, run_out: None }
    };
    let fits = |by: f64| feet.iter().all(|foot| fitted(s, foot, &at(by)).is_some());
    if fits(asked) {
        return None;
    }
    // (twentieths of the size asked, down to a whole tenth of a mm; then halved towards the one above it)
    let mut above = asked;
    let step = (1..20).rev().map(|k| (asked * f64::from(k) / 2.0).floor() / 10.0).find(|&by| {
        let holds = by > 0.0 && fits(by);
        above = if holds { above } else { by };
        holds
    })?;
    let mut good = step;
    while above - good > super::END_FIT {
        let by = 0.5 * (good + above);
        if fits(by) {
            good = by;
        } else {
            above = by;
        }
    }
    // (less the slack its toes are asked with, down to a hundredth)
    let less = (100.0 * (0.98 * good - TOUCH)).floor() / 100.0;
    // (the round size as it is only where its whole toe stays on the floor, not by that slack: 1.8 for a throat
    // of 1.77 hung over the plate's edge)
    let whole = |foot: &Foot| plan(s, foot, &at(step), 0.0, None).is_none_or(|p| !on_floor(foot, &p) || toes_on(foot, &p, 1.0, super::END_FIT));
    let fits = if feet.iter().all(whole) { step.max(less) } else { less };
    (fits > 0.0).then_some(WeldBuildRefusal::TooLarge { key, asked, fits })
}

/// Whether a side of `foot` leans away over its bead.
fn leans_away(foot: &Foot, size: FilletSize) -> bool {
    let back = |n: P3| legs(n, foot.m, size).is_some_and(|(up, [wall, _])| wall * lean(up, n, foot.m) < -LEANS_AWAY);
    foot.runs.iter().any(|run| run.normals.into_iter().any(back))
}

/// Told where a bead ends before its joint does.
pub(super) const STOPS_SHORT: &str = "The bead stops short of the joint's end, where its leg would run off the face there.";

/// The bead along the feet's edges `picks` name, one closed body for each row of them that meets end
/// to end, where a prism a side leaves the corners open: a side leans away over its bead, or a wall
/// cut at a slant ends at a free end (a channel, W133), where the bead stops with the wall and the
/// user is told. Known from the parts before anything is built. `None` for any other picks, no two of
/// them round a corner, and where it does not fit.
pub(super) fn along(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    picks: &[FilletPick],
    size: FilletSize,
    face: FilletFace,
    level: Level,
) -> Option<BuiltWeld> {
    let size = wall_first(size, picks, parts);
    let ask = asks(size, face, None);
    let (feet, stopped) = rows(picks, parts, size, &ask)?;
    let _span = solidcraft_profile::span("weld", "fillet_along_foot");
    let mut built = all(s, parts, &feet, &ask, face, level).ok()?;
    if stopped {
        built.notices.push(WeldNotice::Curved(STOPS_SHORT.to_owned()));
    }
    Some(built)
}

/// The bead along the upright edges `picks` name, one body for each row of them that meets end to end, for a row
/// the kernel's bead refuses (an angle lying on a plate, whose sides end where its bend starts: B3-2). `None`
/// where it does not fit, and for blended toes and a face on each half.
pub(super) fn upright(s: &WeldSettings, parts: &[(&str, &Body)], picks: &[FilletPick], level: Level) -> Option<BuiltWeld> {
    let (face, None) = super::fillet_faces(s) else { return None };
    if s.blend_toes {
        return None;
    }
    let size = wall_first(super::fillet_size(s).ok()?, picks, parts);
    let ask = asks(size, face, None);
    let (feet, stopped) = end_to_end(picks, parts, &ask)?;
    if stopped { None } else { all(s, parts, &feet, &ask, face, level).ok() }
}

/// The feet's edges `picks` name in rows end to end, for [`along`], and whether a free end was stopped short.
/// `None` for the picks it does not take.
fn rows<'p>(picks: &[FilletPick], parts: &[(&str, &'p Body)], size: FilletSize, ask: &dyn Fn(f64) -> Ask) -> Option<(Vec<Foot<'p>>, bool)> {
    let (feet, stopped) = end_to_end(picks, parts, ask)?;
    (stopped || feet.iter().any(|f| leans_away(f, size))).then_some((feet, stopped))
}

/// [`rows`], whether or not a wall leans or an end was stopped.
fn end_to_end<'p>(picks: &[FilletPick], parts: &[(&str, &'p Body)], ask: &dyn Fn(f64) -> Ask) -> Option<(Vec<Foot<'p>>, bool)> {
    let mut left: Vec<(FootEdge, FilletPick)> = Vec::new();
    for pick in picks {
        let edge = foot_edge(pick, parts)?;
        // (one edge named twice, its floor in two faces: not walked twice)
        if left.iter().any(|(e, _)| e.part == edge.part && e.points == edge.points) {
            return None;
        }
        left.push((edge, *pick));
    }
    let (mut feet, mut stopped) = (Vec::new(), false);
    while let Some((edge, pick)) = left.pop() {
        let (part, m) = (edge.part, edge.m);
        let mut walk = vec![(edge.side, edge.points, pick)];
        // on from either end, while an edge picked on the same part meets it there
        loop {
            let (start, end) = (*walk.first()?.1.first()?, *walk.last()?.1.last()?);
            let touches = |e: &FootEdge, p: P3| e.points.first().is_some_and(|&q| near(p, q)) || e.points.last().is_some_and(|&q| near(p, q));
            let Some(k) = left.iter().position(|(e, _)| e.part == part && (touches(e, start) || touches(e, end))) else { break };
            let (mut next, pick) = left.remove(k);
            if touches(&next, end) {
                if !near(*next.points.first()?, end) {
                    next.points.reverse();
                }
                walk.push((next.side, next.points, pick));
            } else {
                if near(*next.points.first()?, start) {
                    next.points.reverse();
                }
                walk.insert(0, (next.side, next.points, pick));
            }
        }
        let mut foot = read(part, m, walk, parts)?;
        stopped |= foot.open && stop_ends(&mut foot, &ask(1.0))?;
        feet.push(foot);
    }
    if feet.iter().all(|f| f.runs.len() < 2) {
        return None;
    }
    Some((feet, stopped))
}

fn near(a: P3, b: P3) -> bool {
    dot(vsub(a, b), vsub(a, b)) < 1e-6
}

/// An edge of a foot lying on a floor: the standing part, the floor's normal, the side face the edge
/// meets and its points.
struct FootEdge {
    part: usize,
    m: P3,
    side: usize,
    points: Vec<P3>,
}

/// The foot's edge that the joint `pick` names lies along. `None` for a joint that is no foot's.
fn foot_edge(pick: &FilletPick, parts: &[(&str, &Body)]) -> Option<FootEdge> {
    let (pair, on) = joint_faces(pick, parts)?;
    [0, 1].into_iter().find_map(|wall| {
        let ((part, side, _), m) = (on[wall], on[1 - wall].2);
        let body = parts[part].1;
        let down = |f: usize| f != side && body.face_plane_normal(f).ok().flatten().is_some_and(|n| dot(n.value, m) < -0.999);
        let off = |points: &[P3]| points.windows(2).map(|w| to_segment(pair[wall], [w[0], w[1]])).fold(f64::INFINITY, f64::min);
        let edges = body.edge_faces_and_points();
        let points = edges
            .iter()
            .filter(|(fs, points)| fs.len() == 2 && points.len() >= 2 && fs.contains(&(side as u32)) && fs.iter().any(|&f| down(f as usize)))
            .map(|(_, points)| points.iter().map(|p| arr(*p)).collect::<Vec<P3>>())
            .filter(|points| points.iter().all(|&p| dot(vsub(p, pair[1 - wall]), m).abs() <= TOUCH))
            .min_by(|a, b| off(a).total_cmp(&off(b)))?;
        Some(FootEdge { part, m, side, points })
    })
}

/// Whether face `face` of part `part` is the wall that rises from the foot's edge `pick` names.
pub(super) fn rises(pick: &FilletPick, parts: &[(&str, &Body)], (part, face): (usize, usize)) -> bool {
    foot_edge(pick, parts).is_some_and(|e| (e.part, e.side) == (part, face))
}

/// Whether the joint `pick` names lies along a wall cut at a slant ([`slanted`]).
pub(super) fn on_slanted_wall(pick: &FilletPick, parts: &[(&str, &Body)]) -> bool {
    foot_edge(pick, parts).is_some_and(|e| {
        let ends = e.points.first().zip(e.points.last());
        ends.is_some_and(|(a, b)| slanted(parts[e.part].1, e.side, [*a, *b]))
    })
}

/// Whether the wall along the joint `pick` names has no height left at an end of its foot: the edge
/// rising there leans in over the foot (a gusset without a nose).
pub(super) fn runs_out(pick: &FilletPick, parts: &[(&str, &Body)]) -> bool {
    foot_edge(pick, parts).is_some_and(|e| {
        let Some((&a, &b)) = e.points.first().zip(e.points.last()) else { return false };
        let Some(foot) = vunit(vsub(b, a)) else { return false };
        let [from, to] = rising(parts[e.part].1, e.side, [a, b]);
        from.is_some_and(|u| dot(u, foot) > 1e-6) || to.is_some_and(|v| dot(v, foot) < -1e-6)
    })
}

/// Whether flat face `wall` of `body` stands cut at a slant on its foot's edge from one of `ends` to
/// the other (a channel's flange, a brace): the edges rising from the two lean the same way. Not a
/// gusset, whose edges do not run alike, nor its nose, upright at the foot.
fn slanted(body: &Body, wall: usize, ends: [P3; 2]) -> bool {
    let Some(foot) = vunit(vsub(ends[1], ends[0])) else { return false };
    let alike = |u: P3, v: P3| dot(u, v) > 1.0 - 1e-6 && dot(u, foot).abs() > 1e-6;
    let [from, to] = rising(body, wall, ends);
    from.zip(to).is_some_and(|(u, v)| alike(u, v))
}

/// The way the edge of flat face `wall` that rises from each of its foot's `ends` runs.
fn rising(body: &Body, wall: usize, ends: [P3; 2]) -> [Option<P3>; 2] {
    let edges = body.edge_faces_and_points();
    let Some(foot) = vunit(vsub(ends[1], ends[0])) else { return [None; 2] };
    let rising = |p: P3| {
        edges.iter().filter(|(fs, _)| fs.contains(&(wall as u32))).find_map(|(_, points)| {
            let (a, b) = (arr(*points.first()?), arr(*points.last()?));
            let way = match (near(a, p), near(b, p)) {
                (true, false) => vsub(b, a),
                (false, true) => vsub(a, b),
                _ => return None,
            };
            vunit(way).filter(|w| dot(*w, foot).abs() < 1.0 - 1e-6)
        })
    };
    ends.map(rising)
}

/// Stops each free end of the open `foot` where the leg would run off a wall cut at a slant
/// ([`slanted`]), as [`super::cut_back_fillet`] a prism's; whether one was moved. `None` where a leg
/// runs off at the end of any other wall, or no place near the end holds both legs.
fn stop_ends(foot: &mut Foot, ask: &Ask) -> Option<bool> {
    let on = |body: &Body, p: P3| body.face_within(p.into(), TOUCH).ok().flatten().is_some();
    let last = foot.runs.len().checked_sub(1)?;
    let mut moved = false;
    for (i, e) in [(0, 0), (last, 1)] {
        let run = foot.runs.get(i)?;
        if run.bend.is_some() {
            continue;
        }
        let (n, [a, b], way) = (run.normals[e], run.ends, run.along[0]);
        let (up, own) = legs(n, foot.m, ask.size)?;
        let [wall, wide] = own.map(|leg| leg + ask.run_out.unwrap_or(0.0));
        let out = vunit(vsub(n, vscale(foot.m, dot(n, foot.m))))?;
        let length = dot(vsub(b, a), way);
        // (over an opening in the floor under its toe the bead runs on: only the wall stops it)
        let holds = |t: f64| on(foot.post.1, vadd(vadd(a, vscale(way, t)), vscale(up, 0.98 * wall)));
        let on_floor = |k: u32| on(foot.floor.1, vadd(vadd(a, vscale(way, length * f64::from(k) / 8.0)), vscale(out, 0.98 * wide)));
        // (a floor that falls away all along is run on under: [`fitted`])
        if !holds(length / 2.0) || !(1..8).any(on_floor) {
            continue;
        }
        let (from, inward) = if e == 0 { (0.0, 1.0) } else { (length, -1.0) };
        let to = pulled_in(from, inward, length / 2.0, holds)?;
        if (to - from).abs() > 1e-9 {
            if !slanted(foot.post.1, run.face, run.ends) {
                return None;
            }
            foot.runs.get_mut(i)?.ends[e] = vadd(a, vscale(way, to));
            moved = true;
        }
    }
    Some(moved)
}

/// Every foot's bead, and what the user is told.
fn all(s: &WeldSettings, parts: &[(&str, &Body)], feet: &[Foot], ask: &dyn Fn(f64) -> Ask, face: FilletFace, level: Level) -> Result<BuiltWeld> {
    let mut built = BuiltWeld { bodies: Vec::new(), notices: Vec::new() };
    let (mut length, mut courses, mut joints, mut least) = (0.0, Vec::new(), 0, 1.0_f64);
    let mut strips = false;
    for foot in feet {
        // (a straight skin has no height to lower)
        let shares = if ask(1.0).bow == 0.0 { &SHARES[..1] } else { &SHARES[..] };
        let (share, plan) = shares.iter().find_map(|&k| Some((k, fitted(s, foot, &ask(k))?))).ok_or(match ask(1.0).run_out {
            Some(_) => WeldBuildRefusal::Picks(
                "blended toes do not fit all around this foot (a run-out past a flat face's end or onto its rounded edge, or a corner too sharp): \
                 set a smaller overlap or size",
            ),
            None => WeldBuildRefusal::Picks(
                "the bead does not fit all around this foot (a side too low or too short, a leg off the end of the part, or a corner too sharp for \
                 this face): set a smaller size",
            ),
        })?;
        least = least.min(share);
        let bead = match rounded(foot, &plan, &ask(share)) {
            Some(bead) => bead,
            None => {
                strips |= ask(share).run_out.is_some();
                sewn(foot, &plan, &ask(share))?
            }
        };
        let clear = clear_of(foot, &plan, &ask(share));
        let clear: Vec<bool> = (0..parts.len()).map(|k| clear.contains(&Some(k))).collect();
        super::keep_clear(std::slice::from_ref(&bead), parts, &clear);
        built.bodies.push(bead);
        let weld = asked(s, parts, foot, ask(1.0).size, face, level);
        built.notices.extend(foot_told(&weld, &joints_of(foot), joints).into_iter().map(WeldNotice::Fillet));
        joints += foot.runs.iter().filter(|r| r.bend.is_none()).count();
        for (run, corner) in foot.runs.iter().zip(&plan.corners) {
            if let Some(c) = corner {
                let corners = if c.is_round() { "wrapped" } else { "mitred" };
                built.notices.push(WeldNotice::Corner { at: run.ends[1], corners, swaps: c.level && run.bend.is_none(), rounds: false });
            }
        }
        let course = course(foot);
        length += course.last().map_or(0.0, |c| c.0);
        courses.push(WeldNotice::PathCourse { points: course });
    }
    match face {
        FilletFace::Convex { height } if least < 1.0 => built.notices.push(WeldNotice::FaceHeightReduced { asked: height, height: least * height }),
        FilletFace::Concave { depth } if least < 1.0 => built.notices.push(WeldNotice::Curved(format!(
            "A concave face {depth:.2} mm deep does not fit all around this foot: it is laid {:.2} mm deep, the most that fits.",
            least * depth
        ))),
        _ => {}
    }
    if strips {
        built.notices.push(WeldNotice::Curved(IN_STRIPS.to_owned()));
    }
    built.notices.push(WeldNotice::PathLength { length });
    built.notices.extend(courses);
    if s.size.contains_key("s") {
        built.notices.push(WeldNotice::PenetrationNotDrawn);
    }
    if row_of(s, 0.0, false).is_some() {
        row_not_shown(s, &mut built.notices);
    }
    Ok(built)
}

/// The foot of part `standing` on a floor of normal `m`, its edges end to end as `walk` has them
/// ([`walked`]), for this builder: `None` at an inside corner, on a floor of more than one part or
/// not flat, and at an edge that is neither straight on a flat side nor on a cylinder.
fn read<'p>(standing: usize, m: P3, walk: Vec<(usize, Vec<P3>, FilletPick)>, parts: &[(&str, &'p Body)]) -> Option<Foot<'p>> {
    let post = parts[standing].1;
    let open = !near(*walk.first()?.1.first()?, *walk.last()?.1.last()?);
    let mut floor: Option<(usize, usize)> = None;
    let mut runs = Vec::new();
    for (face, points, pick) in walk {
        let FilletPick::Faces(pair) = pick else { return None };
        // (the point on the floor, whichever face was clicked first)
        let (part, on, n) = pair.into_iter().filter_map(|p| face_at(parts, p)).find(|f| f.0 != standing)?;
        if dot(n, m) < 1.0 - 1e-6 || floor.get_or_insert((part, on)).0 != part || parts[part].1.planar_face(on).is_none() {
            return None;
        }
        let (a, b) = (*points.first()?, *points.last()?);
        let normal = |p: P3| on_face(post, face, p, TOUCH).map(|(_, n)| n);
        runs.push(if post.planar_face(face).is_some() {
            let n = normal(between(a, b, 0.5))?;
            Run { face, ends: [a, b], normals: [n; 2], along: [vunit(vsub(b, a))?; 2], bend: None }
        } else {
            let FaceSurface::Cylinder { origin, axis, radius } = face_surface(post, face)? else { return None };
            let bend = Bend::through(arr(origin), arr(axis.vec()), radius, m, [a, *points.get(points.len() / 2)?, b])?;
            let (_, first) = bend.root(0.0);
            // (outside the standing part, not in its bore)
            if dot(first, normal(a)?) < 0.0 {
                return None;
            }
            let way = |t: f64| vunit(vsub(bend.root(bend.turn * (t + 1e-4)).0, bend.root(bend.turn * (t - 1e-4)).0));
            Run { face, ends: [a, b], normals: [first, bend.root(bend.turn).1], along: [way(0.0)?, way(1.0)?], bend: Some(bend) }
        });
    }
    let outs = |n: P3| vunit(vsub(n, vscale(m, dot(n, m))));
    for (i, p) in runs.iter().enumerate() {
        if open && i + 1 == runs.len() {
            break;
        }
        let q = &runs[(i + 1) % runs.len()];
        let (a, b) = (outs(p.normals[1])?, outs(q.normals[0])?);
        if dot(a, b) < SMOOTH && dot(q.along[0], a) > -1e-6 {
            return None;
        }
    }
    let (part, floor_face) = floor?;
    Some(Foot { post: (standing, post), floor: (part, parts[part].1), floor_face, m, runs, open, near: TOUCH })
}

/// Two sides whose ways out differ less than this (a cosine) run on into each other.
const SMOOTH: f64 = 1.0 - 1e-11;

/// The way up a wall of normal `n` from a floor of normal `m`, and the legs up the wall and on the
/// floor. `None` for a wall that lies on the floor.
fn legs(n: P3, m: P3, size: FilletSize) -> Option<(P3, [f64; 2])> {
    let up = vunit(vsub(m, vscale(n, dot(m, n))))?;
    if dot(up, m) < 1e-3 {
        return None;
    }
    let legs = match size {
        FilletSize::Legs(legs) => legs,
        // the throat halves the angle between the wall and the floor
        FilletSize::Throat(a) => [a / Some(((1.0 + lean(up, n, m)) / 2.0).max(0.0).sqrt()).filter(|h| *h > 1e-6)?; 2],
    };
    Some((up, legs))
}

/// How far out over the floor the unit `up` a wall of normal `n` goes.
fn lean(up: P3, n: P3, m: P3) -> f64 {
    vunit(vsub(n, vscale(m, dot(n, m)))).map_or(0.0, |out| dot(up, out))
}

/// The section at the foot's point `at` on a wall of normal `n` whose edges run along `edge`, and the
/// way out there; its toe on `under` where the floor falls away.
fn cut(foot: &Foot, at: P3, n: P3, edge: P3, ask: &Ask, shape: &Shape, depth: f64, under: Option<&Body>) -> Option<(P3, Section)> {
    let (up, [wall, wide]) = legs(n, foot.m, ask.size)?;
    let out = vunit(vsub(n, vscale(foot.m, dot(n, foot.m))))?;
    let up = [dot(up, out), dot(up, foot.m)];
    let hit = match under {
        None => 0.0,
        Some(body) => {
            // down the line from toe to toe, to the floor's real face
            let (top, toe) = (placed(at, out, edge, [wall * up[0], wall * up[1]]), placed(at, out, edge, [wide, 0.0]));
            let across = vsub(toe, top);
            let hits = body.face_hits_by_ray(top, vunit(across)?).ok()?;
            let far = hits.iter().map(|h| h.distance).fold(f64::INFINITY, f64::min);
            let hit = 1.0 - far / dot(across, across).sqrt();
            if !hit.is_finite() || hit > 0.01 {
                return None;
            }
            hit.min(0.0)
        }
    };
    Some((out, section(up, [wall, wide], shape, hit, depth)?))
}

/// The skin round `foot` as `ask`ed, run on `depth` under the floor with its toes on `under`. `None`
/// where a section or a corner does not take it, or a side is too short for its corners.
fn plan(s: &WeldSettings, foot: &Foot, ask: &Ask, depth: f64, under: Option<&Body>) -> Option<Plan> {
    let (runs, m) = (&foot.runs, foot.m);
    let out = |n: P3| vunit(vsub(n, vscale(m, dot(n, m))));
    let after = |i: usize| (i + 1) % runs.len();
    let mut smooth = Vec::new();
    for (i, p) in runs.iter().enumerate() {
        smooth.push(foot.ends_at(i) || dot(out(p.normals[1])?, out(runs[after(i)].normals[0])?) > SMOOTH);
    }
    let shape = Shape { bow: ask.bow, run_out: ask.run_out, tip: smooth.contains(&false) };
    // along each run's wall: a rounded corner's own lines, else square up it
    let wall_up = |n: P3| {
        let up = vunit(vsub(m, vscale(n, dot(m, n))))?;
        Some(vscale(up, 1.0 / dot(up, m)))
    };
    // each run's section at its two ends, the same all along a straight one
    let mut sections: Vec<[(P3, Section); 2]> = Vec::new();
    for run in runs {
        let at = |e: usize| match &run.bend {
            Some(bend) => cut(foot, run.ends[e], run.normals[e], bend.edge(), ask, &shape, depth, under),
            None => cut(foot, between(run.ends[0], run.ends[1], 0.5), run.normals[e], wall_up(run.normals[e])?, ask, &shape, depth, under),
        };
        sections.push([at(0)?, at(1)?]);
    }
    let mut ends: Vec<[RunEnd; 2]> = vec![Default::default(); runs.len()];
    let mut corners = Vec::new();
    for (i, p) in runs.iter().enumerate() {
        let j = after(i);
        let q = &runs[j];
        if foot.ends_at(i) {
            // the two free ends, each its own section
            let free = |run: &Run, e: usize, (out, section): &(P3, Section)| -> Option<RunEnd> {
                let (at, edge) = match &run.bend {
                    Some(b) => (b.root(b.turn * e as f64).0, b.edge()),
                    None => (run.ends[e], wall_up(run.normals[e])?),
                };
                let nodes = section.nodes.iter().map(|n| placed(at, *out, edge, *n)).collect();
                Some(RunEnd { root: vsub(at, vscale(edge, depth)), nodes, ..Default::default() })
            };
            (ends[i][1], ends[j][0]) = (free(p, 1, &sections[i][1])?, free(q, 0, &sections[j][0])?);
            corners.push(None);
            continue;
        }
        let ((op, sp), (oq, sq)) = (&sections[i][1], &sections[j][0]);
        // (on the rounded corner's own curve, where the rails round it start)
        let at = match (&p.bend, &q.bend) {
            (Some(b), _) => b.root(b.turn).0,
            (_, Some(b)) => b.root(0.0).0,
            _ => p.ends[1],
        };
        if smooth[i] {
            let edge = match (&p.bend, &q.bend) {
                (Some(b), _) | (_, Some(b)) => b.edge(),
                _ => wall_up(p.normals[1])?,
            };
            let end = |out: P3, section: &Section| RunEnd {
                root: vsub(at, vscale(edge, depth)),
                nodes: section.nodes.iter().map(|n| placed(at, out, edge, *n)).collect(),
                ..Default::default()
            };
            (ends[i][1], ends[j][0]) = (end(*op, sp), end(*oq, sq));
            corners.push(None);
            continue;
        }
        let near = |c: &&crate::weld::CornerAt| dot(vsub(c.at, at), vsub(c.at, at)).sqrt() <= LEANS_AWAY;
        let asked = s.corners_at.iter().find(near).map_or(s.corners.as_str(), |c| c.corners.as_str());
        // (a rounded side has no straight ridge to run up to)
        let mitred = p.bend.is_none() && q.bend.is_none() && fillet_corner(asked) == OutsideCorner::Mitre;
        let sides = [
            Side { out: *op, along: p.along[1], normal: p.normals[1], section: sp },
            Side { out: *oq, along: q.along[0], normal: q.normals[0], section: sq },
        ];
        let c = Corner::new(at, m, sides, depth, mitred, shape.is_straight())?;
        // a rounded side leaning into a sharp corner has no straight toe line for its tip
        if (p.bend.is_some() || q.bend.is_some()) && !c.level {
            return None;
        }
        let end = |side: usize| {
            let high = (side == 0) == c.first_high;
            RunEnd { root: c.root, nodes: c.seams[side].clone(), over: c.over(side), wall: (high && !c.level).then_some(c.low) }
        };
        (ends[i][1], ends[j][0]) = (end(0), end(1));
        corners.push(Some(c));
    }
    let long = runs.iter().zip(&ends).all(|(run, [a, b])| run.bend.is_some() || runs_on(a, b, run.along[0]));
    long.then_some(Plan { depth, ends, corners, straight: shape.is_straight() })
}

/// Whether the skin of a straight side runs on from its end `a` to its end `b` at every height. The two
/// ends may lean the same way, `a`'s tip past `b`'s toe (across a thin sheet at a slant, W318), so each
/// node is held against its own rail's other end, and the tips and what is over them against each other.
fn runs_on(a: &RunEnd, b: &RunEnd, along: P3) -> bool {
    let on = |p: &P3, q: &P3| dot(vsub(*q, *p), along) > 0.05;
    // (a ridge has fewer nodes than a round corner, all in one line with its toe and its tip)
    let rails = if a.nodes.len() == b.nodes.len() { a.nodes.len() } else { 1 };
    let tops = |e: &RunEnd| e.nodes.last().into_iter().chain(&e.over).copied().collect::<Vec<P3>>();
    let far = tops(b);
    a.nodes.iter().zip(&b.nodes).take(rails).all(|(p, q)| on(p, q)) && tops(a).iter().all(|p| far.iter().all(|q| on(p, q)))
}

/// The root and the skin's nodes at places all round `foot`'s bead.
fn stations(foot: &Foot, plan: &Plan) -> Vec<(P3, Vec<P3>)> {
    let mut at = Vec::new();
    for (i, run) in foot.runs.iter().enumerate() {
        let [a, b] = &plan.ends[i];
        // shortcut: a rounded corner by its two ends only; try its middle too where a floor's rounded
        // edge is found to fall away faster between them (a toe past a sharp edge there is told: [`rests`])
        if run.bend.is_none() && a.nodes.len() == b.nodes.len() {
            for t in [0.02, 0.25, 0.5, 0.75, 0.98] {
                at.push((between(a.root, b.root, t), a.nodes.iter().zip(&b.nodes).map(|(p, q)| between(*p, *q, t)).collect()));
            }
        } else {
            at.extend([a, b].map(|e| (e.root, e.nodes.clone())));
        }
        if let Some(c) = &plan.corners[i] {
            at.push((c.root, c.points(0.5).unwrap_or_else(|| c.seams[0].clone())));
        }
    }
    at
}

/// Whether every toe of `plan`, which is not run on under the floor, lies on the floor.
fn on_floor(foot: &Foot, plan: &Plan) -> bool {
    toes_on(foot, plan, 0.98, foot.near)
}

/// Whether the bead of `plan`, not run on under the floor, can run on where its toe is off the floor: the floor lies
/// beside the foot all round, and each straight side's toe rests on it somewhere. Over a notch, a hole or past a corner
/// cut off the floor the size stays, and the user is told where, read off the bead itself round the corners too
/// ([`super::toe_openings`]); the size that fits is for a side whose toe is off all along (AlexanderMech, 24 Dec).
fn rests(foot: &Foot, plan: &Plan) -> bool {
    const PLACES: u32 = 32;
    let floor = foot.floor.1;
    let out = |n: P3| vunit(vsub(n, vscale(foot.m, dot(n, foot.m))));
    foot.runs.iter().zip(&plan.ends).all(|(run, [a, b])| {
        if let Some(bend) = &run.bend {
            let beside = |k: u32| {
                let (at, n) = bend.root(bend.turn * f64::from(k) / 8.0);
                Some(Vec3::from(vadd(at, vscale(out(n)?, super::direct::BESIDE))))
            };
            return (0..=8).map(beside).collect::<Option<Vec<Vec3>>>().is_some_and(|points| on_faces(floor, &points));
        }
        let (Some(from), Some(to), Some(way)) = (a.nodes.first(), b.nodes.first(), out(run.normals[0])) else { return false };
        let toe = |k: u32| {
            let t = 0.02 + 0.96 * f64::from(k) / f64::from(PLACES);
            between(between(a.root, b.root, t), between(*from, *to, t), 0.98)
        };
        let long = dot(vsub(run.ends[1], run.ends[0]), run.along[0]);
        let (on, wide) = ([run.ends[0], run.along[0], way], dot(vsub(*from, a.root), way));
        // (nor along a floor whose own edge runs in under the toe at a slant: the size that fits there)
        !super::direct::slants(floor, foot.floor_face, on, [0.0, long], super::direct::TOE_ASKED * wide)
            && super::direct::lies_beside(floor, on, long)
            && super::direct::some_touch(floor, &(0..=PLACES).map(toe).collect::<Vec<P3>>())
    })
}

/// Whether the places `share` of the way out to every toe of `plan` lie `within` that far of the floor's faces.
fn toes_on(foot: &Foot, plan: &Plan, share: f64, within: f64) -> bool {
    let toe = |(root, nodes): &(P3, Vec<P3>)| Some(Vec3::from(between(*root, *nodes.first()?, share)));
    let toes = stations(foot, plan).iter().map(toe).collect::<Option<Vec<Vec3>>>();
    toes.is_some_and(|toes| foot.floor.1.points_within_faces(&toes, within).is_ok_and(|on| on.iter().all(|on| *on)))
}

/// Whether every one of `points` lies on a face of `body`: asked once for all of them.
fn on_faces(body: &Body, points: &[Vec3]) -> bool {
    body.points_within_faces(points, TOUCH).is_ok_and(|on| on.iter().all(|on| *on))
}

/// How many cells the bead is read in round a corner for what it is clear of.
const FAN: usize = 32;

/// Of the foot's own two parts, by their places, those that nothing of the bead lies in: the floor
/// where it was cut out of the bead, and either where the bead is proved clear of it.
fn clear_of(foot: &Foot, plan: &Plan, ask: &Ask) -> [Option<usize>; 2] {
    let (post, floor) = (foot.post, foot.floor);
    let cut = plan.depth > 0.0;
    let slack = slack(match ask.size {
        FilletSize::Legs([wall, wide]) => wall.min(wide),
        FilletSize::Throat(a) => a,
    });
    let Some(cells) = cells(foot, plan, ask, slack) else { return [None, cut.then_some(floor.0)] };
    let clear = |body: &Body| Under::of(body).is_some_and(|under| under.clear_of(&cells, slack));
    [clear(post.1).then_some(post.0), (cut || clear(floor.1)).then_some(floor.0)]
}

/// The bead in cells, each the corners of a piece of it that lies between them but for a dip of at most
/// `slack`: a straight side whole, a corner in [`FAN`] pieces. `None` where a corner bows out further, or
/// is not read here: a rounded one whose toe lies on the floor's rounded edge (a ray for each piece).
fn cells(foot: &Foot, plan: &Plan, ask: &Ask, slack: f64) -> Option<Vec<Vec<Vec3>>> {
    let shape = Shape { bow: ask.bow, run_out: ask.run_out, tip: plan.corners.iter().any(Option::is_some) };
    let mut out: Vec<Vec<Vec3>> = Vec::new();
    let at = |points: &[&P3]| points.iter().map(|p| Vec3::from(**p)).collect::<Vec<Vec3>>();
    // the cells between each two of a corner's sections, `turn` from the first to the last
    let mut fan = |ribs: Vec<Vec<P3>>, turn: f64| -> Option<()> {
        for pair in ribs.windows(2) {
            let [a, b] = pair else { return None };
            let far = a.iter().zip(b).map(|(p, q)| dot(vsub(*q, *p), vsub(*q, *p)).sqrt()).fold(0.0, f64::max);
            // (an arc bows an eighth of its chord times its turn off it)
            if a.len() != b.len() || far * turn / FAN as f64 / 8.0 > slack {
                return None;
            }
            out.push(at(&a.iter().chain(b).collect::<Vec<&P3>>()));
        }
        Some(())
    };
    let mut sides: Vec<Vec<Vec3>> = Vec::new();
    for ((run, [a, b]), corner) in foot.runs.iter().zip(&plan.ends).zip(&plan.corners) {
        match &run.bend {
            None => {
                let ends = [a, b].into_iter().flat_map(|e| std::iter::once(&e.root).chain(&e.nodes).chain(&e.over).chain(&e.wall));
                sides.push(at(&ends.collect::<Vec<&P3>>()));
            }
            Some(bend) if plan.depth == 0.0 => {
                let rib = |k: usize| {
                    let ((at, n), edge) = (bend.root(bend.turn * k as f64 / FAN as f64), bend.edge());
                    let (way, section) = cut(foot, at, n, edge, ask, &shape, 0.0, None)?;
                    Some(std::iter::once(at).chain(section.nodes.iter().map(|p| placed(at, way, edge, *p))).collect())
                };
                fan((0..=FAN).map(rib).collect::<Option<Vec<Vec<P3>>>>()?, bend.turn.abs())?;
            }
            Some(_) => return None,
        }
        if let Some(c) = corner.as_ref().filter(|c| c.is_round()) {
            let rib = |k: usize| Some(std::iter::once(c.root).chain(c.points(k as f64 / FAN as f64)?).chain([c.tip]).collect());
            // (a corner turns less than half round)
            fan((0..=FAN).map(rib).collect::<Option<Vec<Vec<P3>>>>()?, std::f64::consts::PI)?;
        }
    }
    out.extend(sides);
    Some(out)
}

/// The skin round `foot` with its toes on both parts all round: on the flat face, or run on under a
/// rounded edge as deep as it takes. `None` where it does not fit.
fn fitted(s: &WeldSettings, foot: &Foot, ask: &Ask) -> Option<Plan> {
    let flat = plan(s, foot, ask, 0.0, None);
    // the legs up the walls lie on them
    let on_walls = |plan: &Plan| {
        let mut points: Vec<Vec3> = Vec::new();
        for (_, [a, b]) in foot.runs.iter().zip(&plan.ends).filter(|(run, _)| run.bend.is_none()) {
            let top = |e: &RunEnd| e.wall.or(e.over.last().copied()).or(e.nodes.last().copied()).unwrap_or(e.root);
            points.extend([0.02, 0.5, 0.98].map(|t| Vec3::from(between(between(a.root, b.root, t), between(top(a), top(b), t), 0.98))));
        }
        on_faces(foot.post.1, &points)
    };
    if let Some(flat) = flat
        && on_floor(foot, &flat)
    {
        return on_walls(&flat).then_some(flat);
    }
    // (toes that run out tangent to the floor come down on no rounded edge: its skin would graze it)
    if ask.run_out.is_some() {
        return None;
    }
    let floor = foot.floor.1;
    let widest = foot.runs.iter().filter_map(|r| legs(r.normals[0], foot.m, ask.size)).map(|(_, [_, wide])| wide).fold(0.0, f64::max);
    // every place under the skin's foot in the part, and the skin itself out of it
    let held = |plan: &Plan| {
        let (mut under, mut over): (Vec<Vec3>, Vec<Vec3>) = (Vec::new(), Vec::new());
        for (root, nodes) in stations(foot, plan) {
            let Some(toe) = nodes.first() else { return false };
            under.extend((0..=4).map(|k| Vec3::from(between(root, *toe, f64::from(k) / 4.0))));
            over.extend(nodes.get(1).filter(|_| !plan.straight).map(|p| Vec3::from(*p)));
        }
        let all = |points: &[Vec3], class: PointClass| floor.classify_points(points).is_ok_and(|c| c.iter().all(|c| *c == class));
        all(&under, PointClass::Inside) && (over.is_empty() || all(&over, PointClass::Outside))
    };
    DEPTHS.iter().filter_map(|k| plan(s, foot, ask, k * widest, Some(floor))).find(|p| held(p) && on_walls(p))
}

fn line(a: P3, b: P3) -> EdgeSpec {
    EdgeSpec::Line { a: a.into(), b: b.into() }
}

fn chain(ctrl: &[P3]) -> EdgeSpec {
    EdgeSpec::Chain { degree: 3, ctrl: ctrl.iter().map(|p| Vec3::from(*p)).collect() }
}

/// The outline through `points`, straight from each to the next.
fn outline(points: &[P3]) -> Skin {
    Skin::Flat(points.iter().zip(points.iter().cycle().skip(1)).map(|(a, b)| line(*a, *b)).collect())
}

/// An edge's start, middle and end.
fn three(e: &EdgeSpec) -> [P3; 3] {
    match e {
        EdgeSpec::Chain { ctrl, .. } => {
            let at = |k: usize| ctrl.get(k).map_or([0.0; 3], |p| arr(*p));
            let pieces = ctrl.len().saturating_sub(1) / 3;
            let first = 3 * (pieces / 2);
            let middle = if pieces.is_multiple_of(2) {
                at(first)
            } else {
                vscale(vadd(vadd(at(first), at(first + 3)), vscale(vadd(at(first + 1), at(first + 2)), 3.0)), 0.125)
            };
            [at(0), middle, at(ctrl.len().saturating_sub(1))]
        }
        EdgeSpec::Line { a, b } | EdgeSpec::Arc { a, b, .. } => [arr(*a), between(arr(*a), arr(*b), 0.5), arr(*b)],
        EdgeSpec::Rational(s) => [arr(s.start()), s.point(0.5).map_or([0.0; 3], arr), arr(s.end())],
    }
}

impl Skin {
    /// Its outline: a strip's along the first rail and back along the second.
    fn edges(&self) -> Vec<EdgeSpec> {
        match self {
            Skin::Flat(edges) => edges.clone(),
            Skin::Strip(a, b) => {
                let ([a0, _, a1], [b0, _, b1]) = (three(a), three(b));
                vec![a.clone(), line(a1, b1), b.reversed(), line(b0, a0)]
            }
        }
    }
}

/// The skin's faces round `foot`, the first of them on the floor.
fn faces(foot: &Foot, plan: &Plan, ask: &Ask) -> Option<Vec<Skin>> {
    let shape = Shape { bow: ask.bow, run_out: ask.run_out, tip: plan.corners.iter().any(Option::is_some) };
    let under = (plan.depth > 0.0).then_some(foot.floor.1);
    let mut skin = Vec::new();
    for (i, run) in foot.runs.iter().enumerate() {
        let [a, b] = &plan.ends[i];
        if let Some(bend) = &run.bend {
            // the root's rail, then the nodes'
            let edge = bend.edge();
            let rails = |t: f64| {
                let (at, n) = bend.root(bend.turn * t);
                let (out, section) = cut(foot, at, n, edge, ask, &shape, plan.depth, under)?;
                let root = vsub(at, vscale(edge, plan.depth));
                Some(std::iter::once(root).chain(section.nodes.iter().map(|p| placed(at, out, edge, *p))).collect())
            };
            let rails: Vec<EdgeSpec> = curves(rails, 0.0, 1.0, ROUND_PIECES)?.iter().map(|c| chain(c)).collect();
            let (root, toe, top) = (rails.first()?, rails.get(1)?, rails.last()?);
            skin.push(Skin::Flat(Skin::Strip(root.clone(), toe.clone()).edges()));
            skin.extend(rails.windows(2).skip(1).map(|w| Skin::Strip(w[0].clone(), w[1].clone())));
            skin.push(Skin::Strip(top.clone(), root.clone()));
        } else {
            let (toes, tops) = ((a.nodes.first()?, b.nodes.first()?), (*a.nodes.last()?, *b.nodes.last()?));
            skin.push(outline(&[a.root, b.root, *toes.1, *toes.0]));
            // the wall, up to where the toe line starts and ends on it
            let up_to = |e: &RunEnd, last: P3| e.over.last().copied().unwrap_or(last);
            let wall = [Some(a.root), Some(b.root), b.wall, Some(up_to(b, tops.1)), Some(up_to(a, tops.0)), a.wall];
            skin.push(outline(&wall.into_iter().flatten().collect::<Vec<P3>>()));
            if plan.straight {
                let there = b.nodes.iter().chain(&b.over);
                let back = a.nodes.iter().chain(&a.over).rev();
                skin.push(outline(&there.chain(back).copied().collect::<Vec<P3>>()));
            } else {
                let last = a.nodes.len().checked_sub(2)?;
                for (k, (p, q)) in a.nodes.windows(2).zip(b.nodes.windows(2)).enumerate() {
                    let on = |e: &RunEnd| e.over.last().copied().filter(|_| k == last);
                    let points = [Some(p[0]), Some(q[0]), Some(q[1]), on(b), on(a), Some(p[1])];
                    skin.push(outline(&points.into_iter().flatten().collect::<Vec<P3>>()));
                }
                for (e, top) in [(a, tops.0), (b, tops.1)] {
                    if !e.over.is_empty() {
                        skin.push(outline(&std::iter::once(top).chain(e.over.iter().copied()).collect::<Vec<P3>>()));
                    }
                }
            }
        }
        if let Some(c) = plan.corners[i].as_ref().filter(|c| c.is_round()) {
            round(c, &mut skin)?;
        }
    }
    if foot.open {
        for end in [plan.ends.first().map(|e| &e[0]), plan.ends.last().map(|e| &e[1])].into_iter().flatten() {
            skin.push(outline(&std::iter::once(end.root).chain(end.nodes.iter().copied()).collect::<Vec<P3>>()));
        }
    }
    Some(skin)
}

/// The skin's faces round the sharp corner `c`: its floor, its strips in columns, and the flat
/// pieces up to the tip.
fn round(c: &Corner, skin: &mut Vec<Skin>) -> Option<()> {
    let rails = curves(|s| c.points(s), 0.0, 1.0, SHARP_PIECES)?;
    // the last rail's points before the tip, joined straight: the pieces above them are flat
    let near = rails.len().checked_sub(2)?;
    let piece = |k: usize, j: usize| -> Option<EdgeSpec> {
        let ctrl = rails.get(k)?.get(3 * j..=3 * j + 3)?;
        Some(if k < near {
            chain(ctrl)
        } else {
            let (p, q) = (ctrl[0], ctrl[3]);
            chain(&[p, between(p, q, 1.0 / 3.0), between(p, q, 2.0 / 3.0), q])
        })
    };
    let toes: Vec<EdgeSpec> = (0..SHARP_PIECES).map(|j| piece(0, j)).collect::<Option<_>>()?;
    let ([start, ..], [.., finish]) = (three(toes.first()?), three(toes.last()?));
    skin.push(Skin::Flat(std::iter::once(line(c.root, start)).chain(toes).chain([line(finish, c.root)]).collect()));
    // the lower side's last node, short of the tip on its seam
    let (low_side, low_piece) = if c.first_high { (1, SHARP_PIECES - 1) } else { (0, 0) };
    let short = *c.seams[low_side].last()?;
    for j in 0..SHARP_PIECES {
        for k in 0..near {
            skin.push(Skin::Strip(piece(k, j)?, piece(k + 1, j)?));
        }
        let top = piece(near, j)?;
        let [p, _, q] = three(&top);
        let mut edges = vec![top, line(q, c.tip), line(c.tip, p)];
        if !c.level && j == low_piece {
            let from = if c.first_high { q } else { p };
            let (side, across) = (vsub(from, c.tip), cross(vsub(short, c.tip), vsub(from, c.tip)));
            if dot(across, across) < 1e-12 * dot(side, side) {
                // in line with the seam: a point of that edge
                edges = if c.first_high {
                    vec![edges[0].clone(), line(q, short), line(short, c.tip), line(c.tip, p)]
                } else {
                    vec![edges[0].clone(), line(q, c.tip), line(c.tip, short), line(short, p)]
                };
            } else {
                skin.push(outline(&[from, short, c.tip]));
            }
        }
        skin.push(Skin::Flat(edges));
    }
    Some(())
}

/// The bead of `plan` round a foot whose walls all stand upright, its toes blended: its section along each
/// side and turned round each corner, every face as round as it is, the pieces' ends taken off and the rest
/// sewn into one body (as [`super::relief`], where a union took longer). `None` for any other foot, and where
/// the pieces do not close: the bead is then laid in strips, and the user told.
fn rounded(foot: &Foot, plan: &Plan, ask: &Ask) -> Option<Body> {
    if ask.run_out.is_none() || foot.open || plan.depth > 0.0 {
        return None;
    }
    let (_, sizes) = legs(foot.runs.first()?.normals[0], foot.m, ask.size)?;
    let shape = Shape { bow: ask.bow, run_out: ask.run_out, tip: false };
    let (count, reach) = (foot.runs.len(), sizes[1] + ask.run_out?);
    let mitred = |i: usize| plan.corners[i].as_ref().is_some_and(|c| !c.is_round());
    let mut pieces: Vec<Piece> = Vec::new();
    for (i, run) in foot.runs.iter().enumerate() {
        let ([a, b], before, after) = (&plan.ends[i], (i + count - 1) % count, (i + 1) % count);
        let mitres = [mitred(before).then(|| foot.runs[before].normals[1]), mitred(i).then(|| foot.runs[after].normals[0])];
        pieces.push(match &run.bend {
            Some(bend) => Piece::round_bend(bend)?,
            None => Piece::straight([a.root, b.root], run.normals[0], foot.m, mitres, reach)?,
        });
        if let Some(corner) = plan.corners[i].as_ref().filter(|c| c.is_round()) {
            pieces.push(Piece::round(corner.root, [run.normals[1], foot.runs[after].normals[0]], foot.m)?);
        }
    }
    let opened = |piece: &Piece| -> Option<Body> {
        let region = section_outline(sizes, &shape, piece.off)?;
        let frame = Plane { origin: Vec3::from(piece.at), x: Vec3::from(piece.out), y: Vec3::from(foot.m) };
        let made = match piece.course {
            Course::Straight(long) => solidcraft_kernel::extrude(&frame, &[region], 0.0, long),
            Course::Round(turn) => solidcraft_kernel::revolve(&frame, &[region], Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), turn),
        };
        let mut made = made.ok()?;
        let mut body = made.pop().filter(|_| made.is_empty())?;
        for [at, square] in piece.cuts.into_iter().flatten() {
            let plane = Plane::from_normal(Vec3::from(at), Vec3::from(square))?;
            body = solidcraft_kernel::half_space(&body, &plane, true).ok()?.0?;
        }
        let ends = |&f: &usize| matches!(face_surface(&body, f), Some(FaceSurface::Plane { normal, .. }) if piece.ends_at(arr(normal.vec())));
        let ends: Vec<usize> = (0..body.face_count()).filter(ends).collect();
        if ends.len() == 2 { solidcraft_kernel::remove_faces(&body, &ends).ok() } else { None }
    };
    let skins = pieces.iter().map(opened).collect::<Option<Vec<Body>>>()?;
    let bead = solidcraft_kernel::stitch(&skins.iter().collect::<Vec<_>>(), 0.0).ok()?;
    (bead.open_edge_count().ok()? == 0 && bead.lumps().ok()?.len() == 1).then_some(bead)
}

/// The bead of `plan`, one body, cut to the floor's part where it runs on under it.
fn sewn(foot: &Foot, plan: &Plan, ask: &Ask) -> Result<Body> {
    let skin = faces(foot, plan, ask).ok_or(APART)?;
    let edges: Vec<Vec<EdgeSpec>> = skin.iter().map(Skin::edges).collect();
    let loops: Vec<Vec<[P3; 3]>> = edges.iter().map(|e| e.iter().map(three).collect()).collect();
    let mut over = one_sided(&loops).ok_or(APART)?;
    // the first face, on the floor, looks down
    let look = |points: &[[P3; 3]]| points.iter().fold([0.0; 3], |sum, [a, _, b]| vadd(sum, cross(vsub(*a, points[0][0]), vsub(*b, points[0][0]))));
    if loops.first().is_none_or(|l| l.is_empty() || dot(look(l), foot.m) > 0.0) {
        over.iter_mut().for_each(|o| *o = !*o);
    }
    let specs: Vec<FaceSpec> = skin
        .into_iter()
        .zip(edges)
        .zip(over)
        .map(|((skin, edges), over)| {
            let turned = if over { edges.iter().rev().map(EdgeSpec::reversed).collect() } else { edges };
            let (surface, probe) = match skin {
                Skin::Flat(_) => (SurfSpec::Plane, None),
                Skin::Strip(a, b) => {
                    let ([a0, am, a1], [_, bm, _]) = (three(&a), three(&b));
                    let n = cross(vsub(a1, a0), vsub(bm, am));
                    let n = vunit(if over { vscale(n, -1.0) } else { n });
                    (SurfSpec::Ruled { a, b }, n.map(|n| (Vec3::from(between(am, bm, 0.5)), Vec3::from(n))))
                }
            };
            FaceSpec { loops: vec![turned], surface, probe }
        })
        .collect();
    let mut bead = sew_touching_traced(&specs)?.0;
    if plan.depth > 0.0 {
        bead = solidcraft_kernel::boolean(&bead, foot.floor.1, BoolOp::Cut)?.ok_or(APART)?;
    }
    if bead.lumps()?.len() == 1 { Ok(bead) } else { Err(APART) }
}

/// The root all the way round `foot`, from the start of the side picked and back to it (an open one's
/// from its one end to the other), with how far along each point is.
fn course(foot: &Foot) -> Vec<(f64, P3)> {
    // (a half-round end turns less a step than what a cut across the bead takes for a corner)
    const STEPS: usize = 32;
    let mut points: Vec<P3> = Vec::new();
    for run in &foot.runs {
        points.push(run.ends[0]);
        if let Some(bend) = &run.bend {
            points.extend((1..STEPS).map(|k| bend.root(bend.turn * k as f64 / STEPS as f64).0));
        }
    }
    points.extend(if foot.open { foot.runs.last().map(|run| run.ends[1]) } else { points.first().copied() });
    let mut course: Vec<(f64, P3)> = Vec::new();
    for p in points {
        let run = course.last().map_or(0.0, |&(run, q)| run + dot(vsub(p, q), vsub(p, q)).sqrt());
        course.push((run, p));
    }
    course
}

/// The foot's straight sides as the general builder's notices read joints.
fn joints_of(foot: &Foot) -> Vec<FootJoint> {
    let side = |run: &Run| {
        let (up, _) = legs(run.normals[0], foot.m, FilletSize::Throat(1.0))?;
        Some(FootJoint {
            lean: lean(up, run.normals[0], foot.m),
            at: between(run.ends[0], run.ends[1], 0.5),
            bodies: [0, 1],
            faces: [run.face, foot.floor_face],
        })
    };
    foot.runs.iter().filter(|r| r.bend.is_none()).filter_map(side).collect()
}

/// The weld as the general builder takes it, for its notices.
fn asked<'p>(s: &WeldSettings, parts: &[(&str, &'p Body)], foot: &Foot, size: FilletSize, face: FilletFace, level: Level) -> FilletWeld<'p> {
    FilletWeld {
        part: parts[foot.post.0].1,
        others: vec![parts[foot.floor.0].1],
        picks: Vec::new(),
        // (the throat as asked: the notices count a concave face's dip themselves)
        size: match (size, face) {
            (FilletSize::Throat(a), FilletFace::Concave { depth }) => FilletSize::Throat(a - depth),
            _ => size,
        },
        face,
        other_side: false,
        spans: Vec::new(),
        row: None,
        start: None,
        start_at: None,
        way: None,
        ends: [End::Square; 2],
        corner: OutsideCorners::from(OutsideCorner::Wrap),
        family: Family::of_weld(&s.symbol_standard, s.quality.as_deref()),
        level,
        concavity: s.tolerances.get(crate::weld_tolerance::Deviation::Concavity.key()).copied(),
        second: None,
    }
}
