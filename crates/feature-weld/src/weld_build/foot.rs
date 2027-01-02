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
//! Round a leaning foot they are the rational patches from each corner's section to the next, sewn
//! ([`bent`]). Where neither closes, a run-out is laid in flat strips, and told ([`IN_STRIPS`]).
//!
//! Some of a foot's edges picked, meeting at such a corner (a channel cut at a slant, #24180 W133):
//! the same bead along them, its two free ends square, tapered or rounded ([`along`], [`ended`]).
//!
//! A penetration's root is laid in the skin itself, from toe to toe in the legs' place, where the foot's sides run on
//! smoothly into each other ([`carried`]); else it is a prism under each flat side, united with the bead ([`fused`]).
//!
//! Its From/To and intermittent lengths are laid by whoever lays them on a bead's path: each foot's
//! closed course is told ([`WeldNotice::PathCourse`], in the bodies' order), and a weld that has
//! them is built whole and says so.

use cad_geom::bezier::SpaceBezier;
use cad_geom::ring_section::{
    Bend, Corner, CornerFace, Course, FreeEnd, Piece, Place, RingFace, Section, Shape, Side, Toes, Way, between, curves, one_sided,
    outline as section_outline, placed, room_inside, section, skin_between, stays_clear, stays_out,
};
use solidcraft_geom::PlaneGeom as _;
use solidcraft_kernel::api::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel::bead::End;
use solidcraft_kernel::{
    Body, BoolOp, EdgeCurveKind, EdgeSpec, FaceSpec, FaceSurface, PointClass, SurfSpec, boolean, half_space, profiles, sew_touching_traced,
};
use solidcraft_weld_curved::{ROOT_STRIPS, slack};

use super::clear::Under;
use super::{
    BuiltWeld, FootLoop, GAP_SLACK, Result, TOUCH, WeldBuildRefusal, WeldNotice, arr, cross, distance_within, dot, face_at, face_surface,
    fillet_corner, foot_loop, joint_faces, on_face, pulled_in, row_not_shown, row_of, to_segment, vadd, vscale, vsub, vunit, walked,
};
use crate::weld::WeldSettings;
use crate::weld_fillet::{
    ENDS_SHORTENED, FilletFace, FilletNotice, FilletPick, FilletSize, FilletWeld, FootJoint, OutsideCorner, OutsideCorners, foot_told, holes_told,
};
use crate::weld_tolerance::Level;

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

/// The least (mm) a throat falls short by that shows in the notice of it, which has two decimals.
const SHOWN: f64 = 0.005;

thread_local!(static STRIPS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });

/// What `build` makes with blended toes laid in flat strips, and told ([`IN_STRIPS`]), round every foot: for a
/// length whose end the kernel cuts through no round face.
pub(super) fn in_strips<R>(build: impl FnOnce() -> R) -> R {
    let before = STRIPS.replace(true);
    let made = build();
    STRIPS.set(before);
    made
}

/// Told where blended toes are not laid round ([`rounded`], [`bent`]).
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
    /// Whether it runs round the inside of its part, by a rounded corner there: a window's, a tube's.
    fn hollow(&self) -> bool {
        self.runs.iter().any(|run| run.bend.is_some_and(|bend| bend.inside))
    }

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
    /// The throat with penetration.
    deep: Option<f64>,
}

impl Ask {
    /// Its face, as a penetration's depth is measured from it.
    fn face(&self) -> FilletFace {
        if self.bow < 0.0 { FilletFace::Concave { depth: -self.bow } } else { FilletFace::Flat }
    }
}

/// What is asked with a share of the face's height.
fn asks(size: FilletSize, face: FilletFace, run_out: Option<f64>, deep: Option<f64>) -> impl Fn(f64) -> Ask {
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
        deep,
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
    /// The points of a penetration's root, from the toe on the floor to the one up the wall, without the two.
    below: Vec<P3>,
}

/// The whole skin before it is made.
struct Plan {
    depth: f64,
    ends: Vec<[RunEnd; 2]>,
    /// The corner after each run, where it is sharp.
    corners: Vec<Option<Corner>>,
    straight: bool,
}

/// A face of the skin: a flat one by its outline, the strip between two rails, or a patch by its control
/// rows and its outline.
enum Skin {
    Flat(Vec<EdgeSpec>),
    Strip(EdgeSpec, EdgeSpec),
    Patch(Vec<SpaceBezier>, Vec<EdgeSpec>),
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
/// toes; but one that is swept at once, [`upright_around`]), known from the parts before anything is
/// built, and for one this does not take (an inside
/// corner, a curved floor) or cannot fit (an upright foot by a sharp edge of the part under it: the
/// kernel's bead names the size that fits there). Where a leaning foot's bead does not fit, the size
/// that does is named here.
/// shortcut: the outside only; upgrade when a leaning brace welded inside its hollow too is asked for.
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
    let feet = feet_in(picks, parts)?;
    let ask = asks(size, face, run_out, s.size.get("s").copied());
    // (round the inside of a window: swept at once, or the kernel's, B35-11)
    if feet.iter().any(Foot::hollow) {
        return if run_out.is_none() { upright_around(s, parts, picks, &feet, &ask(1.0), face, level).map(Ok) } else { None };
    }
    let needs = |foot: &Foot| {
        let flat = Ask { size, bow: 0.0, run_out: None, deep: None };
        leans_away(foot, size) || plan(s, foot, &flat, 0.0, None).is_some_and(|p| !on_floor(foot, &p))
    };
    if run_out.is_none() && !feet.iter().any(needs) {
        return upright_around(s, parts, picks, &feet, &ask(1.0), face, level).map(Ok);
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

/// The bead all around the one foot of `feet`, its walls upright and its legs on bare metal all the way ([`bare`]): the
/// kernel's own, but its section swept along each side and turned round each corner at once ([`rounded`]). The kernel
/// proves each toe piece by piece and unites the corners one by one, a second for a box section, and comes to the same
/// bead. Told as that one is, its joints numbered as `picks` has them. `None` for any other, the kernel's then (W651).
/// shortcut: whole, one foot, no penetration; upgrade when lengths or roots round such a foot are seen to be slow.
fn upright_around(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    picks: &[FilletPick],
    feet: &[Foot],
    ask: &Ask,
    face: FilletFace,
    level: Level,
) -> Option<BuiltWeld> {
    let [foot] = feet else { return None };
    if foot.open || foot.runs.len() != picks.len() || ask.deep.is_some() || row_of(s, 0.0, false).is_some() {
        return None;
    }
    let skin = plan(s, foot, ask, 0.0, None)?;
    // the corner after each run: whether it lies between two flat sides
    let next = |i: usize| &foot.runs[(i + 1) % foot.runs.len()];
    let flat = |i: usize| foot.runs[i].bend.is_none() && next(i).bend.is_none();
    let sharp: Vec<(usize, &Corner)> = skin.corners.iter().enumerate().filter_map(|(i, c)| Some((i, c.as_ref()?))).collect();
    // (a mitre asked beside a rounded side is the kernel's to refuse)
    let mitred = |corners: &str| fillet_corner(corners) == OutsideCorner::Mitre;
    let mitre = mitred(&s.corners) || s.corners_at.iter().any(|c| mitred(&c.corners));
    if (mitre && sharp.iter().any(|(i, _)| !flat(*i))) || !height_fits(foot, ask) || !bare(foot, &sharp, ask) {
        return None;
    }
    let _span = solidcraft_profile::span("weld", "fillet_upright_foot");
    // each joint picked: its wall, and the floor under it
    let joint = |pick: &FilletPick| -> Option<FootJoint> {
        let (_, on) = joint_faces(pick, parts)?;
        let of = |part: usize| on.iter().find(|x| x.0 == part).map(|x| x.1);
        let faces = [of(foot.post.0)?, of(foot.floor.0)?];
        let run = foot.runs.iter().find(|run| run.face == faces[0])?;
        let at = run.bend.as_ref().map_or_else(|| between(run.ends[0], run.ends[1], 0.5), |bend| bend.root(0.5 * bend.turn).0);
        Some(FootJoint { lean: 0.0, at, bodies: [0, 1], faces })
    };
    let joints = picks.iter().map(joint).collect::<Option<Vec<FootJoint>>>()?;
    let bead = rounded(foot, &skin, ask)?;
    let clear = clear_of(foot, &skin, ask);
    let clear: Vec<bool> = (0..parts.len()).map(|k| clear.contains(&Some(k))).collect();
    super::keep_clear(std::slice::from_ref(&bead), parts, &clear);
    let told = foot_told(&asked(s, parts, foot, ask.size, face, level), &joints, 0);
    let mut notices: Vec<WeldNotice> = told.into_iter().map(WeldNotice::Fillet).collect();
    let long = |run: &Run| run.bend.as_ref().map_or_else(|| dot(vsub(run.ends[1], run.ends[0]), run.along[0]), |b| b.radius * b.turn.abs());
    notices.push(WeldNotice::PathLength { length: foot.runs.iter().map(long).sum() });
    notices.extend(sharp.iter().map(|&(i, c)| WeldNotice::Corner {
        at: foot.runs[i].ends[1],
        corners: if c.is_round() { "wrapped" } else { "mitred" },
        swaps: flat(i),
        rounds: false,
    }));
    Some(BuiltWeld { bodies: vec![bead], notices })
}

/// Whether the face of `ask` is no higher or deeper than the kernel's bead takes between the upright walls and the floor.
fn height_fits(foot: &Foot, ask: &Ask) -> bool {
    let room = || {
        let toes = toes(foot, foot.runs.first()?.normals[0], ask)?;
        super::direct::height_room(toes.map(|toe| [toe.x, toe.y, 0.0]), ask.bow > 0.0)
    };
    ask.bow == 0.0 || room().is_some_and(|room| ask.bow.abs() <= super::direct::BOUND_SHARE * room)
}

/// Whether the legs of `ask` lie on bare metal all the way round `foot`: no edge of the floor under them or under the
/// ridges of its `sharp` corners, and none on its walls lower than the leg up them, but for the edges between two of those.
/// In a window ([`Foot::hollow`]) none anywhere on the floor in it, all its corners rounded, and room for the legs across
/// from each other.
fn bare(foot: &Foot, sharp: &[(usize, &Corner)], ask: &Ask) -> bool {
    // (a toe may end right on the plate's edge, but not past it)
    const ROUNDING: f64 = 1e-6;
    let Some((_, [high, wide])) = foot.runs.first().and_then(|run| legs(run.normals[0], foot.m, ask.size)) else { return false };
    let toe = |c: &Corner| c.seams[0].first().map_or(0.0, |toe| dot(vsub(*toe, c.root), vsub(*toe, c.root)).sqrt());
    let wide = sharp.iter().map(|(_, c)| toe(c)).fold(wide, f64::max) - ROUNDING;
    let high = high - GAP_SLACK;
    let mut outline: Vec<P3> = course(foot).into_iter().map(|(_, p)| p).collect();
    outline.pop();
    let Some(&root) = outline.first() else { return false };
    let up = |p: P3| dot(vsub(p, root), foot.m);
    if foot.hollow() {
        // (a little over the leg: toes that meet across it are the kernel's to refuse)
        let over = 1.02 * wide;
        let turns = foot.runs.iter().all(|run| run.bend.is_none_or(|bend| bend.inside && bend.radius > over));
        if !sharp.is_empty() || !turns || !room_inside(&outline, foot.m, over) {
            return false;
        }
    }
    // (a curved edge at places close enough together to be it)
    let along = |body: &Body, e: usize, points: &[Vec3]| -> Option<Vec<P3>> {
        if matches!(body.edge_curve_kind(e), EdgeCurveKind::Line) {
            return Some(points.iter().map(|p| arr(*p)).collect());
        }
        let curve = body.edge_curve(e)?;
        let [a, b] = curve.interval();
        (0..=512).map(|k| curve.point(a + (b - a) * f64::from(k) / 512.0).map(arr)).collect()
    };
    let floor = foot.floor.1.edge_faces_and_points();
    let mut on_floor = floor.iter().enumerate().filter(|(_, (_, points))| points.iter().all(|p| up(arr(*p)).abs() <= TOUCH));
    let walls: Vec<u32> = foot.runs.iter().map(|run| run.face as u32).collect();
    let post = foot.post.1.edge_faces_and_points();
    let mut on_wall = post.iter().enumerate().filter(|(_, (faces, _))| faces.iter().filter(|f| walls.contains(f)).count() == 1);
    let clear = |line: &[P3]| if foot.hollow() { stays_out(line, &outline, foot.m) } else { stays_clear(line, &outline, foot.m, wide) };
    on_floor.all(|(e, (_, points))| along(foot.floor.1, e, points).is_some_and(|line| clear(&line)))
        && on_wall.all(|(e, (_, points))| {
            along(foot.post.1, e, points).is_some_and(|line| line.iter().all(|p| up(*p) <= TOUCH) || line.iter().all(|p| up(*p) >= high))
        })
}

/// The bead all around the feet of `s` whose corners stand on slits up to `slit` wide in the floor: over one a toe
/// lies at most half of it off the metal. `None` for a weld this builder does not lay, and where it does not fit.
pub(super) fn over_slits(s: &WeldSettings, parts: &[(&str, &Body)], slit: f64) -> Option<BuiltWeld> {
    let (face, None) = super::fillet_faces(s) else { return None };
    if s.blend_toes || s.both_sides || s.side == "other" {
        return None;
    }
    let picks = super::around_feet(s, parts).filter(|feet| !feet.open)?.picks;
    let size = wall_first(super::fillet_size(s).ok()?, &picks, parts);
    let mut feet = feet_of(&picks, parts)?;
    feet.iter_mut().for_each(|foot| foot.near = 0.5 * slit);
    all(s, parts, &feet, &asks(size, face, None, None), face, super::level(s)).ok()
}

/// [`feet_in`], round the outside of their parts only.
fn feet_of<'p>(picks: &[FilletPick], parts: &[(&str, &'p Body)]) -> Option<Vec<Foot<'p>>> {
    feet_in(picks, parts).filter(|feet| !feet.iter().any(Foot::hollow))
}

/// The feet `picks`' joints go all around, each once. `None` where a foot is not read ([`read`]) or has
/// a side that is no joint of the weld.
fn feet_in<'p>(picks: &[FilletPick], parts: &[(&str, &'p Body)]) -> Option<Vec<Foot<'p>>> {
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
    let ask = asks(size, face, None, None);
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
        Ask { size, bow: 0.0, run_out: None, deep: None }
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
    run_out: Option<f64>,
    level: Level,
) -> Option<BuiltWeld> {
    let size = wall_first(size, picks, parts);
    let ask = asks(size, face, run_out, s.size.get("s").copied());
    let (feet, stopped) = rows(picks, parts, size, &ask)?;
    let _span = solidcraft_profile::span("weld", "fillet_along_foot");
    let mut built = all(s, parts, &feet, &ask, face, level).ok()?;
    if let Some(ends) = ends_of(s, parts, &feet) {
        let (mut shorter, mut square) = (false, false);
        for (bead, foot) in built.bodies.iter_mut().zip(&feet) {
            let plan = SHARES.iter().find_map(|&k| fitted(s, foot, &ask(k)));
            match plan.and_then(|plan| ended(bead, foot, &plan, ends)) {
                Some((one, short)) => (*bead, shorter) = (one, shorter || short),
                None => square = true,
            }
        }
        let told = [(shorter, ENDS_SHORTENED), (square, super::lying::ENDS_SQUARE)];
        built.notices.extend(told.into_iter().filter(|(so, _)| *so).map(|(_, text)| WeldNotice::Curved(text.to_owned())));
    }
    if stopped {
        built.notices.push(WeldNotice::Curved(STOPS_SHORT.to_owned()));
    }
    Some(built)
}

/// The shapes of the ends of the bead `s` along open `feet`, the first one's first end first: where they differ the start is the end
/// nearest the saved one. `None` where both are square.
fn ends_of(s: &WeldSettings, parts: &[(&str, &Body)], feet: &[Foot]) -> Option<[End; 2]> {
    let [first, last] = super::end_shapes(s);
    if [first, last] == [End::Square; 2] {
        return None;
    }
    let runs = &feet.first()?.runs;
    let tips = [runs.first()?.ends[0], runs.last()?.ends[1]];
    let saved = super::picked(s, "start", parts).ok().and_then(|start| start.first().and_then(|p| p.at));
    let turned = saved.is_some_and(|p| to_segment(p, [tips[1]; 2]) < to_segment(p, [tips[0]; 2]));
    Some(if turned { [last, first] } else { [first, last] })
}

/// The `bead` along the open `foot`, laid by `plan`, with its two free ends shaped as `ends`, and whether one is shorter than it would be with
/// room. `None` where an end is at a rounded corner, or the kernel does not cut it.
fn ended(bead: &Body, foot: &Foot, plan: &Plan, ends: [End; 2]) -> Option<(Body, bool)> {
    let (mut whole, mut shorter) = (bead.clone(), false);
    let last = foot.runs.len().checked_sub(1)?;
    for (end, i, e, sense) in [(ends[0], 0, 0, -1.0), (ends[1], last, 1, 1.0)] {
        if end == End::Square {
            continue;
        }
        let run = foot.runs.get(i).filter(|run| foot.open && run.bend.is_none())?;
        let tip = &plan.ends.get(i)?[e];
        let free = FreeEnd { root: tip.root, out: vscale(run.along[e], sense), nodes: &tip.nodes, room: to_segment(run.ends[0], [run.ends[1]; 2]) };
        let half = |body: &Body, at: P3, into: P3| half_space(body, &Plane::from_normal(at.into(), into)?, true).ok()?.0;
        let short = if end == End::Taper {
            let (into, short) = free.fall()?;
            whole = half(&whole, free.root, into)?;
            short
        } else {
            let (middle, place, short) = free.round()?;
            // (what else of the bead lies past that place, along another side of the foot, stays)
            let past = half(&whole, middle, free.out)?.lumps().ok()?;
            let own: Vec<Body> = past.into_iter().filter(|one| distance_within(one, free.root, TOUCH) <= TOUCH).collect();
            let [own] = &own[..] else { return None };
            // (cut off the whole bead: laid together again from its pieces, one with a leaning corner's smooth face is refused)
            if let Some(off) = boolean(own, &profiles::ball([0.0; 3], 1.0, Some(&place)).ok()?, BoolOp::Cut).ok()? {
                whole = boolean(&whole, &off, BoolOp::Cut).ok()??;
            }
            short
        };
        shorter |= short;
    }
    Some((whole, shorter))
}

/// [`along`] where others of `picks` run round an inside corner of the part (a channel's inside picked with its outside,
/// W133): the bead round the corners outside, and those others built as the weld they are alone. `None` where either has none.
pub(super) fn along_outside(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    picks: &[FilletPick],
    size: FilletSize,
    face: FilletFace,
    run_out: Option<f64>,
    level: Level,
) -> Option<BuiltWeld> {
    let [outside, others] = rows_apart(picks, parts, &asks(size, face, run_out, None))?;
    let mut built = along(s, parts, &outside, size, face, run_out, level)?;
    let named = others.iter().map(|pick| super::as_face_picks(&super::joint_picks(pick, parts)?, parts)).collect::<Option<Vec<_>>>()?;
    let mut rest = s.clone();
    rest.picks.retain(|kind, _| kind == "start");
    rest.picks.insert("line".to_owned(), named.concat());
    let (mut more, _) = super::fillet_side(&rest, parts, level, false, None, 0.0, false).ok()?;
    // (each row's own path, for the lengths cut along it)
    let courses = super::lengths::courses(&rest, parts, false, &more);
    let long = |n: &WeldNotice| matches!(n, WeldNotice::PathLength { .. });
    if !more.notices.iter().any(long) {
        let run = |n: &WeldNotice| if let WeldNotice::PathCourse { points } = n { points.last().map(|p| p.0) } else { None };
        more.notices.push(WeldNotice::PathLength { length: courses.iter().filter_map(run).sum() });
    }
    let own: Vec<usize> = (outside.len()..picks.len()).collect();
    for notice in &mut more.notices {
        if let WeldNotice::Fillet(notice) = notice {
            super::corners::number(notice, &own);
        }
    }
    super::gapped::one_path(&mut built, &mut more);
    built.bodies.extend(more.bodies);
    built.notices.extend(more.notices);
    built.notices.extend(courses);
    Some(built)
}

/// `picks` in the rows of foot edges that meet end to end: those of the rows [`along`] can take, and the others. `None` where
/// either are none, or a pick is no foot's edge.
fn rows_apart(picks: &[FilletPick], parts: &[(&str, &Body)], ask: &dyn Fn(f64) -> Ask) -> Option<[Vec<FilletPick>; 2]> {
    let ends = |e: &FootEdge| [e.points.first().copied(), e.points.last().copied()];
    let mut found: Vec<Vec<(FootEdge, FilletPick)>> = Vec::new();
    for pick in picks {
        let edge = foot_edge(pick, parts)?;
        let at = ends(&edge);
        let meets = |other: &FootEdge| other.part == edge.part && ends(other).iter().flatten().any(|&p| at.iter().flatten().any(|&q| near(p, q)));
        let (met, mut left): (Vec<_>, Vec<_>) = found.into_iter().partition(|row| row.iter().any(|(other, _)| meets(other)));
        let mut row: Vec<(FootEdge, FilletPick)> = met.into_iter().flatten().collect();
        row.push((edge, *pick));
        left.push(row);
        found = left;
    }
    let rows = found.into_iter().map(|row| row.into_iter().map(|(_, pick)| pick).collect::<Vec<FilletPick>>());
    let (outside, others): (Vec<_>, Vec<_>) = rows.partition(|row| end_to_end(row, parts, ask).is_some());
    (!outside.is_empty() && !others.is_empty()).then(|| [outside.concat(), others.concat()])
}

/// Whether the fillet `s` laid whole is one bead round the corners of the leaning foot's edges picked ([`along`],
/// [`along_outside`], asked before any other builder): its From/To and lengths are cut out of that bead. The builder that lays
/// them itself makes a bead a side, the corners bare (W133).
pub(super) fn laid_along(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    let read = || -> Option<bool> {
        let other = s.weld_type != "fillet" || s.side == "other" || s.all_around;
        if other || super::end_shapes(s) != [End::Square; 2] {
            return None;
        }
        let (face, None) = super::fillet_faces(s) else { return None };
        let line = super::picked(s, "line", parts).ok()?;
        let picks = super::fillet_joints(&line, parts).0;
        if !super::corners::under_leaning_walls(&picks, parts) || !super::box_corner::vertices(&picks, parts).is_empty() {
            return None;
        }
        let size = super::fillet_size(s).ok()?;
        let run_out = s.blend_toes.then(|| s.overlap.unwrap_or(super::BLEND_OVERLAP));
        let fits = |picks: &[FilletPick]| {
            let size = wall_first(size, picks, parts);
            let ask = asks(size, face, run_out, None);
            let shares = if ask(1.0).bow == 0.0 { &SHARES[..1] } else { &SHARES[..] };
            let fit = |foot: &Foot| shares.iter().any(|&k| fitted(s, foot, &ask(k)).is_some());
            rows(picks, parts, size, &ask).is_some_and(|(feet, _)| feet.iter().all(fit))
        };
        Some(fits(&picks) || rows_apart(&picks, parts, &asks(size, face, run_out, None)).is_some_and(|[outside, _]| fits(&outside)))
    };
    read().unwrap_or(false)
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
    let ask = asks(size, face, None, s.size.get("s").copied());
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
        let mut foot = read(part, m, walk, parts).filter(|foot| !foot.hollow())?;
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

/// Whether `a` and `b` are one point that two faces share, but for rounding: two sides of a foot that leans 1 degree end less than a
/// thousandth apart on its edge, which [`near`] takes for one.
fn same(a: P3, b: P3) -> bool {
    dot(vsub(a, b), vsub(a, b)) < 1e-18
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

/// Every foot's bead, and what the user is told: with its penetration, else, where one does not close with it, without.
fn all(s: &WeldSettings, parts: &[(&str, &Body)], feet: &[Foot], ask: &dyn Fn(f64) -> Ask, face: FilletFace, level: Level) -> Result<BuiltWeld> {
    let built = every(s, parts, feet, ask, face, level);
    if built.is_ok() || ask(1.0).deep.is_none() {
        return built;
    }
    every(s, parts, feet, &|share: f64| Ask { deep: None, ..ask(share) }, face, level)
}

/// [`all`], as `ask`ed.
fn every(s: &WeldSettings, parts: &[(&str, &Body)], feet: &[Foot], ask: &dyn Fn(f64) -> Ask, face: FilletFace, level: Level) -> Result<BuiltWeld> {
    let mut built = BuiltWeld { bodies: Vec::new(), notices: Vec::new() };
    let (mut length, mut courses, mut joints, mut least) = (0.0, Vec::new(), 0, 1.0_f64);
    let mut unfused: Option<WeldNotice> = None;
    let (mut strips, mut raised, mut under): (bool, Option<[f64; 2]>, [Option<[f64; 2]>; 2]) = (false, None, [None; 2]);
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
        let flat = STRIPS.get();
        let round = if flat || ask(share).run_out.is_none() { None } else { rounded(foot, &plan, &ask(share)) };
        let smooth = if flat || round.is_some() { None } else { bent(foot, &plan, &ask(share)) };
        let (bead, clear) = if let Some(bead) = round {
            (bead, clear_of(foot, &plan, &ask(share)))
        } else if let Some(bent) = smooth {
            raised = furthest(raised.into_iter().chain(bent.raised), LEANS_AWAY);
            under = [0, 1].map(|k| furthest(under[k].into_iter().chain(bent.under[k]), SHOWN));
            (bent.bead, bent.clear)
        } else {
            strips |= ask(share).run_out.is_some();
            let throats = plan.corners.iter().flatten().filter_map(Corner::face).map(|face| face.throats);
            under[0] = furthest(under[0].into_iter().chain(throats.filter(|[asked, built]| built < asked)), SHOWN);
            (sewn(foot, &plan, &ask(share))?, clear_of(foot, &plan, &ask(share)))
        };
        let clear: Vec<bool> = (0..parts.len()).map(|k| clear.contains(&Some(k))).collect();
        super::keep_clear(std::slice::from_ref(&bead), parts, &clear);
        let (bead, told) = fused(foot, &plan, &ask(share), bead);
        unfused = unfused.or(told);
        built.bodies.push(bead);
        // (told of the crown as it is laid; blended toes run out along the parts)
        let crown = if let FilletFace::Convex { height } = face { FilletFace::Convex { height: share * height } } else { face };
        let weld = asked(s, parts, foot, ask(1.0).size, crown, level);
        let mut told = foot_told(&weld, &joints_of(foot), joints);
        told.retain(|n| !(s.blend_toes && matches!(n, FilletNotice::ToeAngleUnderStandard { .. })));
        built.notices.extend(told.into_iter().map(WeldNotice::Fillet));
        // (a hole under a toe, of its joint and part, as the kernel's bead is told)
        if !on_floor(foot, &plan) {
            let side = |(i, joint): (usize, &FootJoint)| (joints + i + 1, [(0, joint.faces[0]), (1, joint.faces[1])], ask(1.0).size);
            let sides: Vec<(usize, [(usize, usize); 2], FilletSize)> = joints_of(foot).iter().enumerate().map(side).collect();
            let named = |part: usize| parts[if part == 0 { foot.post.0 } else { foot.floor.0 }].0.to_owned();
            built.notices.extend(holes_told(&[foot.post.1, foot.floor.1], &sides, crown).into_iter().map(|n| match n {
                FilletNotice::HoleUnderToe { joint, part } => WeldNotice::HoleUnderToe { joint, part: named(part) },
                n => WeldNotice::Fillet(n),
            }));
        }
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
    if let Some([asked, built_to]) = raised {
        built.notices.push(WeldNotice::WallToeRaised { asked, built: built_to });
    }
    let legs_asked = matches!(ask(1.0).size, FilletSize::Legs(_));
    for (leg, [asked, built_to]) in [false, true].into_iter().zip(under).filter_map(|(leg, size)| Some((leg, size?))) {
        built.notices.push(WeldNotice::CornerUnderSize { leg, legs_asked, asked, built: built_to });
    }
    if strips {
        built.notices.push(WeldNotice::Curved(IN_STRIPS.to_owned()));
    }
    built.notices.push(WeldNotice::PathLength { length });
    built.notices.extend(courses);
    // (laid without the one asked for)
    let without = s.size.contains_key("s") && ask(1.0).deep.is_none();
    built.notices.extend(if without { Some(WeldNotice::PenetrationNotDrawn) } else { unfused });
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
            let mut bend = Bend::through(arr(origin), arr(axis.vec()), radius, m, [a, *points.get(points.len() / 2)?, b])?;
            // (in the standing part's bore its wall looks at the axis)
            bend.inside = dot(bend.first, normal(a)?) < 0.0;
            let (_, first) = bend.root(0.0);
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

/// The two toes of the bead on a wall of normal `n`, up the wall and on the floor, in its section's plane (out over
/// the floor and up from it, the corner at the origin).
fn toes(foot: &Foot, n: P3, ask: &Ask) -> Option<[Vec2; 2]> {
    let (up, legs) = legs(n, foot.m, ask.size)?;
    let [wall, wide] = legs.map(|leg| leg + ask.run_out.unwrap_or(0.0));
    Some([Vec2::new(wall * lean(up, n, foot.m), wall * dot(up, foot.m)), Vec2::new(wide, 0.0)])
}

/// The points of the root a penetration has under `section`, from its toe on the floor to the one up the wall, without
/// the two ([`super::deep::points`]). None where no penetration is asked.
fn below(section: &Section, ask: &Ask) -> Vec<[f64; 2]> {
    let points = || {
        let [toe, top] = [section.nodes.first()?, section.nodes.last()?].map(|p| Vec2::new(p[0], p[1]));
        super::deep::points(top, toe, ask.face(), ask.deep?)
    };
    points().unwrap_or_default().into_iter().rev().map(|p| [p.x, p.y]).collect()
}

/// [`toes`] where the legs end, before any run-out.
fn plain_toes(foot: &Foot, n: P3, ask: &Ask) -> Option<[Vec2; 2]> {
    toes(foot, n, &Ask { run_out: None, ..*ask })
}

/// Why the penetration of `ask` gives the bead round `foot` no root: on no side is it deeper than the bead is thick.
fn no_deeper(foot: &Foot, ask: &Ask) -> Option<WeldNotice> {
    let side = |run: &Run| super::deep::under_legs(plain_toes(foot, run.normals[0], ask)?, Vec2::new(0.0, 0.0), ask.face(), ask.deep?).err();
    let mut whys = foot.runs.iter().map(side);
    let first = whys.next().flatten();
    first.filter(|_| whys.all(|why| why.is_some()))
}

/// Whether the skin of `plan` has the root of a penetration in it, in the place of its faces on the two parts: a foot
/// whose sides run on smoothly into each other, sharp toes, all on the flat face. Round a sharp corner the root of the
/// one side, which reaches in behind the wall, runs into the other's; a rounded one has to be rounder than it reaches.
fn carried(foot: &Foot, plan: &Plan, ask: &Ask) -> bool {
    let Some(deep) = ask.deep else { return false };
    let clear = |run: &Run| {
        let reach = |n: P3| {
            let [top, toe] = toes(foot, n, ask)?;
            Some(super::deep::points(top, toe, ask.face(), deep)?.iter().fold(0.0, |far: f64, p| far.max(-p.x)))
        };
        run.bend.as_ref().is_none_or(|bend| run.normals.into_iter().all(|n| reach(n).is_some_and(|far| far < bend.radius)))
    };
    plan.depth == 0.0
        && ask.run_out.is_none()
        && plan.corners.iter().all(Option::is_none)
        && plan.ends.iter().flatten().all(|end| end.below.len() + 1 == ROOT_STRIPS)
        && foot.runs.iter().all(clear)
        && no_deeper(foot, ask).is_none()
}

/// `bead` round `foot` in one with the root of its penetration, and what the user is told where it has none: in the
/// skin already ([`carried`]), else a prism under each flat side.
/// shortcut: none under a corner there, as under an upright foot's, nor where the leg runs onto a rounded edge; upgrade
/// when one is asked for.
fn fused(foot: &Foot, plan: &Plan, ask: &Ask, bead: Body) -> (Body, Option<WeldNotice>) {
    if ask.deep.is_none() || carried(foot, plan, ask) {
        return (bead, None);
    }
    if let Some(why) = no_deeper(foot, ask) {
        return (bead, Some(why));
    }
    let (mut bead, mut told) = (bead, None);
    for i in 0..foot.runs.len() {
        let root = if plan.depth > 0.0 { None } else { side_root(foot, plan, ask, i) };
        let one = root.and_then(|root| {
            let one = solidcraft_kernel::boolean(&bead, &root, BoolOp::Union).ok().flatten()?;
            super::holds_both(&one, &bead, &root).then_some(one)
        });
        match one.filter(|one| one.lumps().is_ok_and(|lumps| lumps.len() == 1)) {
            Some(one) => bead = one,
            None => told = Some(WeldNotice::PenetrationNotDrawn),
        }
    }
    let sharp = plan.corners.iter().any(Option::is_some);
    (bead, told.or(sharp.then_some(WeldNotice::PenetrationNotAtCorners)))
}

/// The root under the flat side `i` of `foot`, between its legs and the arc from toe to toe, as long as the side is:
/// cut off in the plane of the wall beside it at a sharp corner, for past that wall it would stand in the air. `None`
/// for a rounded side.
fn side_root(foot: &Foot, plan: &Plan, ask: &Ask, i: usize) -> Option<Body> {
    let (run, count) = (foot.runs.get(i)?, foot.runs.len());
    if run.bend.is_some() {
        return None;
    }
    let (n, way, corner) = (run.normals[0], run.along[0], Vec2::new(0.0, 0.0));
    let ([top, toe], (_, sizes)) = (toes(foot, n, ask)?, legs(n, foot.m, ask.size)?);
    let arc = super::deep::arc(top, toe, plain_toes(foot, n, ask)?, ask.face(), ask.deep?)?;
    let segs = vec![arc, Seg2::Line { a: toe, b: corner }, Seg2::Line { a: corner, b: top }];
    let out = vunit(vsub(n, vscale(foot.m, dot(n, foot.m))))?;
    let frame = Plane { origin: Vec3::from(run.ends[0]), x: Vec3::from(out), y: Vec3::from(foot.m) };
    // each end's plane, looking out of the side
    let before = (i + count - 1) % count;
    let wall_beside = |corner: usize, n: P3| plan.corners.get(corner).is_some_and(Option::is_some).then_some(n);
    let ends = [
        wall_beside(before, foot.runs.get(before)?.normals[1]).unwrap_or(vscale(way, -1.0)),
        wall_beside(i, foot.runs.get((i + 1) % count)?.normals[0]).unwrap_or(way),
    ];
    // (a wall that leans, or stands askew to the side, cuts it that much farther along)
    let square = ends.iter().map(|n| dot(*n, way).abs()).fold(1.0, f64::min);
    if square < 0.05 {
        return None;
    }
    let over = 2.0 * (sizes[0] + sizes[1] + ask.deep? + ask.run_out.unwrap_or(0.0)) / square;
    let along = cross(out, foot.m);
    let long = dot(vsub(run.ends[1], run.ends[0]), along);
    let region = Region2 { outer: Loop2 { segs }, holes: Vec::new() };
    let mut root = solidcraft_kernel::extrude_planar_regions(&frame, &[region], long.min(0.0) - over, long.max(0.0) + over).ok()?;
    for (at, n) in run.ends.into_iter().zip(ends) {
        let plane = Plane::from_normal(Vec3::from(at), Vec3::from(n))?;
        root = solidcraft_kernel::half_space(&root, &plane, false).ok()?.0?;
    }
    Some(root)
}

/// The `strips` of a root, each with how high it lies, the lowest first: [`sewn`] has the skin's first face look down.
fn lowest_first(mut strips: Vec<(f64, Skin)>) -> impl Iterator<Item = Skin> {
    strips.sort_by(|a, b| a.0.total_cmp(&b.0));
    strips.into_iter().map(|(_, strip)| strip)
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
                let below = below(section, ask).into_iter().map(|p| placed(at, *out, edge, p)).collect();
                Some(RunEnd { root: vsub(at, vscale(edge, depth)), nodes, below, ..Default::default() })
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
                below: below(section, ask).into_iter().map(|p| placed(at, out, edge, p)).collect(),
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
        // (round an upright edge the skin turns with no crease as it is, and a rounded side has no one way up to the edge)
        let edge = vsub(c.low, c.root);
        let leans = dot(edge, edge) > dot(edge, m) * dot(edge, m) * (1.0 + 1e-12);
        let c = if leans && shape.is_straight() && p.bend.is_none() && q.bend.is_none() { c.smoothed(m, sides) } else { c };
        // a rounded side leaning into a sharp corner has no straight toe line for its tip
        if (p.bend.is_some() || q.bend.is_some()) && !c.level {
            return None;
        }
        let end = |side: usize| {
            let high = (side == 0) == c.first_high;
            RunEnd { root: c.root, nodes: c.seams[side].clone(), over: c.over(side), wall: (high && !c.level).then_some(c.low), ..Default::default() }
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
    let (cut, slack) = (plan.depth > 0.0, slack_of(ask.size));
    let Some(cells) = cells(foot, plan, ask, slack) else { return [None, cut.then_some(foot.floor.0)] };
    proved_clear(foot, &cells, slack, cut)
}

/// The slack a bead of `size` is proved clear of a part with.
fn slack_of(size: FilletSize) -> f64 {
    slack(match size {
        FilletSize::Legs([wall, wide]) => wall.min(wide),
        FilletSize::Throat(a) => a,
    })
}

/// [`clear_of`] of a bead in `cells`; `cut`: the floor's part was cut out of it.
fn proved_clear(foot: &Foot, cells: &[Vec<Vec3>], slack: f64, cut: bool) -> [Option<usize>; 2] {
    let (post, floor) = (foot.post, foot.floor);
    let clear = |body: &Body| Under::of(body).is_some_and(|under| under.clear_of(cells, slack));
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
    // the legs up the walls lie on them at both ends of each side (over an opening between those the bead runs on)
    let on_walls = |plan: &Plan| {
        let mut points: Vec<Vec3> = Vec::new();
        for (_, [a, b]) in foot.runs.iter().zip(&plan.ends).filter(|(run, _)| run.bend.is_none()) {
            let top = |e: &RunEnd| e.wall.or(e.over.last().copied()).or(e.nodes.last().copied()).unwrap_or(e.root);
            points.extend([0.02, 0.98].map(|t| Vec3::from(between(between(a.root, b.root, t), between(top(a), top(b), t), 0.98))));
        }
        on_faces(foot.post.1, &points)
    };
    if flat.as_ref().is_some_and(|flat| on_floor(foot, flat)) {
        return flat.filter(on_walls);
    }
    let runs_on = |flat: Option<Plan>| flat.filter(|flat| rests(foot, flat) && on_walls(flat));
    // (toes that run out tangent to the floor come down on no rounded edge: its skin would graze it)
    if ask.run_out.is_some() {
        return runs_on(flat);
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
    DEPTHS.iter().filter_map(|k| plan(s, foot, ask, k * widest, Some(floor))).find(|p| held(p) && on_walls(p)).or_else(|| runs_on(flat))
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

/// The outline through `points`, along those of `curves` that go from one to the next, and straight elsewhere: two faces that share such a
/// curve have the very same edge there.
fn outline_along(points: &[P3], curves: &[SpaceBezier]) -> Skin {
    let edge = |(a, b): (&P3, &P3)| {
        let from_to = |curve: &SpaceBezier| same(arr(curve.start()), *a) && same(arr(curve.end()), *b);
        let back = || curves.iter().map(SpaceBezier::reversed).find(&from_to);
        curves.iter().copied().find(&from_to).or_else(back).map_or_else(|| line(*a, *b), |curve| EdgeSpec::Rational(Box::new(curve)))
    };
    Skin::Flat(points.iter().zip(points.iter().cycle().skip(1)).map(edge).collect())
}

/// A face of a ring's smooth skin.
fn ring_skin(face: RingFace) -> Skin {
    let edge = |s: &SpaceBezier| if s.degree() == 1 { line(arr(s.start()), arr(s.end())) } else { EdgeSpec::Rational(Box::new(*s)) };
    let edges: Vec<EdgeSpec> = face.edges.iter().map(edge).collect();
    match face.rows {
        Some(rows) => Skin::Patch(rows, edges),
        None => Skin::Flat(edges),
    }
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
            Skin::Flat(edges) | Skin::Patch(_, edges) => edges.clone(),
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
    let rooted = carried(foot, plan, ask);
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
                let below = if rooted { below(&section, ask) } else { Vec::new() };
                Some(std::iter::once(root).chain(section.nodes.iter().copied().chain(below).map(|p| placed(at, out, edge, p))).collect())
            };
            let rails: Vec<EdgeSpec> = curves(rails, 0.0, 1.0, ROUND_PIECES)?.iter().map(|c| chain(c)).collect();
            let (rails, below) = rails.split_at(rails.len().checked_sub(if rooted { ROOT_STRIPS - 1 } else { 0 })?);
            let (root, toe, top) = (rails.first()?, rails.get(1)?, rails.last()?);
            if rooted {
                let around: Vec<&EdgeSpec> = std::iter::once(toe).chain(below).chain([top]).collect();
                let high = |rail: &EdgeSpec| dot(three(rail)[1], foot.m);
                let strips = around.windows(2).map(|w| (high(w[0]) + high(w[1]), Skin::Strip(w[0].clone(), w[1].clone())));
                skin.extend(lowest_first(strips.collect()));
            } else {
                skin.push(Skin::Flat(Skin::Strip(root.clone(), toe.clone()).edges()));
            }
            skin.extend(rails.windows(2).skip(1).map(|w| Skin::Strip(w[0].clone(), w[1].clone())));
            if !rooted {
                skin.push(Skin::Strip(top.clone(), root.clone()));
            }
        } else {
            let (toes, tops) = ((a.nodes.first()?, b.nodes.first()?), (*a.nodes.last()?, *b.nodes.last()?));
            if rooted {
                let around = |e: &RunEnd, toe: P3, top: P3| std::iter::once(toe).chain(e.below.iter().copied()).chain([top]).collect::<Vec<P3>>();
                let (p, q) = (around(a, *toes.0, tops.0), around(b, *toes.1, tops.1));
                let strips = p.windows(2).zip(q.windows(2)).map(|(p, q)| (dot(vadd(p[0], p[1]), foot.m), outline(&[p[0], q[0], q[1], p[1]])));
                skin.extend(lowest_first(strips.collect()));
            } else {
                skin.push(outline(&[a.root, b.root, *toes.1, *toes.0]));
                // the wall, up to where the toe line starts and ends on it
                let up_to = |e: &RunEnd, last: P3| e.over.last().copied().unwrap_or(last);
                let wall = [Some(a.root), Some(b.root), b.wall, Some(up_to(b, tops.1)), Some(up_to(a, tops.0)), a.wall];
                let corners = [(i + foot.runs.len() - 1) % foot.runs.len(), i].map(|k| plan.corners[k].as_ref().and_then(Corner::face));
                let climbs: Vec<SpaceBezier> = corners.into_iter().flatten().filter_map(CornerFace::climb).collect();
                skin.push(outline_along(&wall.into_iter().flatten().collect::<Vec<P3>>(), &climbs));
            }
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
            match c.face() {
                Some(face) => skin.extend(face.faces()?.map(ring_skin)),
                None => round(c, &mut skin)?,
            }
        }
    }
    if foot.open {
        for end in [plan.ends.first().map(|e| &e[0]), plan.ends.last().map(|e| &e[1])].into_iter().flatten() {
            let corner = if rooted { None } else { Some(end.root) };
            let back = end.below.iter().rev().filter(|_| rooted);
            skin.push(outline(&corner.into_iter().chain(end.nodes.iter().chain(back).copied()).collect::<Vec<P3>>()));
        }
    }
    Some(skin)
}

/// The skin's faces round the sharp corner `c` that has no smooth one: its floor, its strips in columns, and
/// the flat pieces up to the tip.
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

/// The bead of `plan` round a foot whose walls all stand upright, its toes blended or sharp: its section along each
/// side and turned round each corner, every face as round as it is, the pieces' ends taken off and the rest
/// sewn into one body (as [`super::relief`], where a union took longer). `None` for any other foot, and where
/// the pieces do not close: the bead is then laid in strips, and the user told.
fn rounded(foot: &Foot, plan: &Plan, ask: &Ask) -> Option<Body> {
    if foot.open || plan.depth > 0.0 {
        return None;
    }
    let (_, sizes) = legs(foot.runs.first()?.normals[0], foot.m, ask.size)?;
    let shape = Shape { bow: ask.bow, run_out: ask.run_out, tip: false };
    let (count, reach) = (foot.runs.len(), sizes[1] + ask.run_out.unwrap_or(0.0));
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

/// Of sizes as asked and as built, the two that differ most, by more than `least`.
fn furthest(sizes: impl Iterator<Item = [f64; 2]>, least: f64) -> Option<[f64; 2]> {
    let apart = |[asked, built]: &[f64; 2]| (built - asked).abs();
    sizes.filter(|size| apart(size) > least).max_by(|p, q| apart(p).total_cmp(&apart(q)))
}

/// What [`bent`] makes.
struct Bent {
    bead: Body,
    /// As [`clear_of`].
    clear: [Option<usize>; 2],
    /// Where a wall toe runs up to a higher side's: how high its own ends, and how high it is built.
    raised: Option<[f64; 2]>,
    /// Where a corner's throat, and where its leg on the wall, stays under the size asked: that and its own.
    under: [Option<[f64; 2]>; 2],
}

/// The bead of `plan` round a foot with walls that lean, its toes blended, or its face arched: the skin from the section at each
/// corner to the next ([`skin_between`]), a rounded corner's in quarter turns at most (half a turn is no
/// one conic), a large one's in more pieces ([`Bend::pieces`]).
/// `None` where that does not close, or a corner's toe, further out than the strips' for its throat,
/// runs off the floor: the bead is then laid in strips, and the user told.
fn bent(foot: &Foot, plan: &Plan, ask: &Ask) -> Option<Bent> {
    // (toes that do not run out: an arched face round sharp corners that both sides run up to, without a root in the skin)
    let sharp = ask.run_out.is_none();
    let arched = ask.bow != 0.0 && !carried(foot, plan, ask) && plan.corners.iter().flatten().all(Corner::is_round);
    if foot.open || plan.depth > 0.0 || (sharp && !arched) {
        return None;
    }
    let (runs, m) = (&foot.runs, foot.m);
    let shape = Shape { bow: ask.bow, run_out: ask.run_out, tip: false };
    // on a wall of normal `n`: the section, the way out over the floor, and the way up the wall for each step up
    let on_wall = |n: P3| -> Option<(Toes, P3, P3)> {
        let (up, sizes) = legs(n, m, ask.size)?;
        let out = vunit(vsub(n, vscale(m, dot(n, m))))?;
        Some((Toes::new([dot(up, out), dot(up, m)], sizes, &shape)?, out, vscale(up, 1.0 / dot(up, m))))
    };
    // after each run: its last section and the next one's first, one and the same but round a sharp corner
    let mut joints: Vec<[Place; 2]> = Vec::new();
    for (i, p) in runs.iter().enumerate() {
        let q = &runs[(i + 1) % runs.len()];
        let (one, other) = (on_wall(p.normals[1])?, on_wall(q.normals[0])?);
        joints.push(match &plan.corners[i] {
            Some(c) if c.is_round() => {
                let rise = vsub(c.low, c.root);
                let edge = vscale(rise, 1.0 / dot(rise, m));
                // (a rounded side whose own lines run off the corner's edge has no such patch)
                if [p, q].iter().any(|run| run.bend.as_ref().is_some_and(|b| !near(b.edge(), edge))) {
                    return None;
                }
                let top = one.0.top().max(other.0.top());
                [&one, &other].map(|(toes, out, _)| Place::new(c.root, *out, edge, toes, if sharp { toes.top() } else { top }))
            }
            Some(c) => [Place::mitred(c.root, [one.1, other.1], m, &one.0)?; 2],
            None => {
                // (a flat side's own section, so that its faces stay flat)
                let (toes, out, up) = if p.bend.is_none() { one } else { other };
                let (at, edge) = match (&p.bend, &q.bend) {
                    (Some(b), _) => (b.root(b.turn).0, b.edge()),
                    (_, Some(b)) => (b.root(0.0).0, b.edge()),
                    _ => (p.ends[1], up),
                };
                [Place::new(at, out, edge, &toes, toes.top()); 2]
            }
        });
    }
    let (mut skin, mut on_walls, mut on_floor): (Vec<RingFace>, Vec<Vec3>, Vec<Vec3>) = Default::default();
    let (mut toes, mut throats, mut climbs): (Vec<[f64; 2]>, Vec<[f64; 2]>, Vec<[f64; 2]>) = Default::default();
    // where a corner's own skin ends along its edge, between two sides that are not as high
    let mut edges: Vec<(P3, SpaceBezier)> = Vec::new();
    let mut cells: Vec<Vec<Vec3>> = Vec::new();
    let mut lay = |from: &Place, to: &Place, way: Way| -> Option<()> {
        let (faces, throat) = skin_between(from, to, way, m)?;
        if !matches!(way, Way::Side(_)) {
            // (the floor toe's face starts with the edge it ends at)
            let toe = faces.get(1)?.edges.first()?;
            on_floor.extend((1..8).map(|k| toe.point(f64::from(k) / 8.0)).collect::<Option<Vec<Vec3>>>()?);
        }
        // (a patch lies between its control points)
        let curves = faces.iter().flat_map(|face| face.edges.iter().chain(face.rows.iter().flatten()));
        cells.push(curves.flat_map(|curve| curve.ctrl().iter().filter_map(|q| q.project())).collect());
        throats.push([from.throat().min(to.throat()), throat]);
        if sharp && matches!(way, Way::Corner(_)) {
            let end = faces.last().and_then(|face| face.rows.as_ref()?.last().copied());
            edges.extend(end.filter(|end| !same(arr(end.start()), arr(end.end()))).map(|end| (from.root, end)));
        }
        skin.extend(faces);
        Some(())
    };
    for (i, run) in runs.iter().enumerate() {
        let (from, to) = (joints[(i + runs.len() - 1) % runs.len()][1], joints[i][0]);
        for (place, n) in [(&from, run.normals[0]), (&to, run.normals[1])] {
            toes.push([on_wall(n)?.0.top(), dot(vsub(place.tip, place.root), m)]);
        }
        if let Some(bend) = &run.bend {
            let quarters = (bend.turn.abs() / std::f64::consts::FRAC_PI_2 - 1e-9).ceil().max(1.0) as usize;
            let turn = bend.turn / quarters as f64;
            // where each piece ends: more of them round a large corner beside a wall that leans away, where the floor
            // toe has to stand out for the throat (in one piece 9 mm at a corner of radius 30)
            let mut stops: Vec<f64> = Vec::new();
            for q in 0..quarters {
                let ends = [q, q + 1].map(|k| {
                    let n = bend.root(turn * k as f64).1;
                    let (up, [_, wide]) = legs(n, m, ask.size)?;
                    Some((lean(up, n, m), wide))
                });
                let [Some((one, wide)), Some((other, wider))] = ends else { return None };
                let pieces = if one.min(other) < -1e-6 { bend.pieces(turn, wide.min(wider)) } else { 1 };
                stops.extend((1..=pieces).map(|k| turn * (q as f64 + k as f64 / pieces as f64)));
            }
            let (mut last, mut start, count) = (from, 0.0, stops.len());
            for (k, stop) in stops.into_iter().enumerate() {
                let next = if k + 1 == count {
                    to
                } else {
                    let (at, n) = bend.root(stop);
                    let (toes, out, _) = on_wall(n)?;
                    Place::new(at, out, bend.edge(), &toes, toes.top())
                };
                let ways = [bend.way(start)?, bend.way(stop)?];
                lay(&last, &next, Way::Bend(ways, stop - start))?;
                if let FilletSize::Legs([wall, _]) = ask.size {
                    // (half way round the piece its height up the wall is the mean of its ends'; the one asked goes by the lean there)
                    let (there, ..) = on_wall(bend.root(0.5 * (start + stop)).1)?;
                    climbs.push([wall, wall * 0.5 * (last.knee() + next.knee()) / there.knee()]);
                }
                (last, start) = (next, stop);
            }
        } else {
            let high = |place: &Place| between(place.root, place.tip, 0.98);
            on_walls.extend([0.02, 0.5, 0.98].map(|t| Vec3::from(between(high(&from), high(&to), t))));
            lay(&from, &to, Way::Side(run.along[0]))?;
        }
        if plan.corners[i].as_ref().is_some_and(Corner::is_round) {
            let ways = [run.along[1], runs[(i + 1) % runs.len()].along[0]];
            lay(&joints[i][0], &joints[i][1], Way::Corner(ways))?;
        }
    }
    // (a side beside a higher one has its toe run up to that one's)
    if !on_faces(foot.post.1, &on_walls) || !on_faces(foot.floor.1, &on_floor) {
        return None;
    }
    let part = |face: RingFace| {
        let flat = face.rows.is_none();
        edges.iter().filter(|_| flat).try_fold(face, |face, (root, end)| face.parted(*root, end))
    };
    let skin = skin.into_iter().map(part).collect::<Option<Vec<RingFace>>>()?.into_iter().map(ring_skin);
    Some(Bent {
        bead: laid(foot, skin.collect(), 0.0).ok()?,
        clear: proved_clear(foot, &cells, slack_of(ask.size), false),
        raised: furthest(toes.into_iter(), LEANS_AWAY),
        under: [throats, climbs].map(|sizes| furthest(sizes.into_iter().filter(|[asked, built]| built < asked), SHOWN)),
    })
}

/// The bead of `plan`, one body, in strips.
fn sewn(foot: &Foot, plan: &Plan, ask: &Ask) -> Result<Body> {
    laid(foot, faces(foot, plan, ask).ok_or(APART)?, plan.depth)
}

/// The corner `piece` between two beads of unlike sizes, its skin in the one smooth face of a leaning foot's corner ([`Corner::smoothed`]),
/// between the same two ends (W244): the kernel's turns the section as it grows, and leaves both beads with a crease. `None` for
/// any other piece: between beads as large, whose skin is a cone, beads with an arched face, and walls that lean.
pub(super) fn between_sizes(piece: &Body) -> Option<Body> {
    let mut places: Vec<P3> = Vec::new();
    let mut lines: Vec<[usize; 2]> = Vec::new();
    for (_, points) in piece.edge_faces_and_points() {
        let ends = [points.first()?, points.last()?].map(|p| {
            let p = arr(*p);
            places.iter().position(|q| dot(vsub(*q, p), vsub(*q, p)).sqrt() <= TOUCH).unwrap_or_else(|| {
                places.push(p);
                places.len() - 1
            })
        });
        // (a straight edge may be written as a curve)
        let [from, to] = ends.map(|k| places[k]);
        if points.iter().all(|p| to_segment(arr(*p), [from, to]) <= TOUCH) {
            lines.push(ends);
        }
    }
    // the two toes, each joined to its own end on the edge over the corner: the corner, two toes and two ends in all
    let over = |root: P3, m: P3, p: P3| {
        let high = dot(vsub(p, root), m);
        let aside = vsub(vsub(p, root), vscale(m, high));
        (high > TOUCH && dot(aside, aside).sqrt() <= TOUCH).then_some(high)
    };
    let joined = |a: usize, b: usize| lines.iter().any(|line| *line == [a, b] || *line == [b, a]);
    let read = |root: usize, m: P3| -> Option<[(P3, f64); 2]> {
        let tops: Vec<(usize, f64)> = (0..places.len()).filter_map(|k| Some((k, over(places[root], m, places[k])?))).collect();
        let toe = |(top, high): (usize, f64)| {
            let level = |k: &usize| *k != root && dot(vsub(places[*k], places[root]), m).abs() <= TOUCH;
            (0..places.len()).filter(level).find(|&k| joined(k, top)).map(|k| (places[k], high))
        };
        let [one, other] = tops[..] else { return None };
        Some([toe(one)?, toe(other)?])
    };
    if places.len() != 5 {
        return None;
    }
    // (up the edge from the corner: the one place with two others over it on a line, each square over a toe)
    let (root, m, ends) = lines.iter().flat_map(|[a, b]| [[*a, *b], [*b, *a]]).find_map(|[root, top]| {
        let m = vunit(vsub(places[top], places[root]))?;
        Some((places[root], m, read(root, m)?))
    })?;
    let foot = |toe: P3| dot(vsub(toe, root), vsub(toe, root)).sqrt();
    let [(one, high), (other, higher)] = ends;
    if (high - higher).abs() <= TOUCH && (foot(one) - foot(other)).abs() <= TOUCH {
        return None;
    }
    let outs = [vunit(vsub(one, root))?, vunit(vsub(other, root))?];
    let round = dot(cross(outs[0], outs[1]), m).signum();
    let sections = ends.map(|(toe, high)| Section { foot: foot(toe), top: [0.0, high], nodes: vec![[foot(toe), 0.0], [0.0, high]] });
    let side = |k: usize| Side { out: outs[k], along: vscale(cross(m, outs[k]), round), normal: outs[k], section: &sections[k] };
    let sides = [side(0), side(1)];
    let corner = Corner::new(root, m, sides, 0.0, false, true)?.smoothed(m, sides);
    let [floor, face] = corner.face()?.faces()?;
    // (the higher end's own face runs on over the lower one's)
    let end = |(toe, high): (P3, f64)| {
        let tip = vadd(root, vscale(m, high));
        let low = Some(corner.low).filter(|low| !same(*low, tip));
        let climb: Vec<SpaceBezier> = corner.face().and_then(CornerFace::climb).into_iter().collect();
        outline_along(&[Some(root), Some(toe), Some(tip), low].into_iter().flatten().collect::<Vec<P3>>(), &climb)
    };
    closed(vec![ring_skin(floor), ring_skin(face), end(ends[0]), end(ends[1])], m).ok()
}

/// The closed skin `skin` round `foot`, its first face on the floor, as one body; cut to the floor's part
/// where it runs on `depth` under it.
fn laid(foot: &Foot, skin: Vec<Skin>, depth: f64) -> Result<Body> {
    let mut bead = closed(skin, foot.m)?;
    if depth > 0.0 {
        bead = solidcraft_kernel::boolean(&bead, foot.floor.1, BoolOp::Cut)?.ok_or(APART)?;
    }
    if bead.lumps()?.len() == 1 { Ok(bead) } else { Err(APART) }
}

/// The closed skin `skin` as a body, its first face on a floor of normal `m`.
fn closed(skin: Vec<Skin>, m: P3) -> Result<Body> {
    let edges: Vec<Vec<EdgeSpec>> = skin.iter().map(Skin::edges).collect();
    let loops: Vec<Vec<[P3; 3]>> = edges.iter().map(|e| e.iter().map(three).collect()).collect();
    let mut over = one_sided(&loops).ok_or(APART)?;
    // the first face, on the floor, looks down
    let look = |points: &[[P3; 3]]| points.iter().fold([0.0; 3], |sum, [a, _, b]| vadd(sum, cross(vsub(*a, points[0][0]), vsub(*b, points[0][0]))));
    if loops.first().is_none_or(|l| l.is_empty() || dot(look(l), m) > 0.0) {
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
                Skin::Patch(rows, _) => (SurfSpec::Patch { rows }, None),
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
    Ok(sew_touching_traced(&specs)?.0)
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
        family: s.family(),
        level,
        concavity: s.tolerances.get(crate::weld_tolerance::Deviation::Concavity.key()).copied(),
        convexity: s.tolerances.get(crate::weld_tolerance::Deviation::Convexity.key()).copied(),
        second: None,
    }
}
