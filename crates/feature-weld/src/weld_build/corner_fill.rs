//! A folded corner filled as if its relief were never cut (#24180 W112, step 1): the two sheets that
//! run up to it are carried on across it from their own bends, and what of them the part lacks is the
//! fill. The relief's shape is never read, so a torn, round or wide cutout, leaning walls, bends of two
//! radii and returns turned out are one case.
//!
//! Each bend's section, square to its axis, is the flat sheet beside it that both bends share (the
//! base), the bend, and the start of its wall. Both sections carried over the corner, less what lies
//! outside either sheet's outside (where the walls stand round the corner) or inside either's inside
//! (where they turn away from it), are the uncut corner.

use solidcraft_kernel::api::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel::{Body, BoolOp, FaceSurface, extrude_planar_regions, face_surface};

use super::relief::{self, fitted};
use super::{
    BuiltWeld, Picked, ReliefFace, Result, TOUCH, WeldBuildRefusal, WeldNotice, WeldTask, arr, beside, build_with, cross, distance, distance_within,
    dot, keep_clear, picked, picked_as_saved, relief_face, relief_half, vadd, vscale, vsub, vunit, wants_passes,
};
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_edge::{home_of, moved_body};
use bends::{all_arms, near_round};
use cad_geom::ball_corner::BallCorner;
use cad_geom::bend_corner::{BendSkin, crease};
use cad_geom::det::DetMath;
use cut_wall::{WallCut, wall_cuts};

mod bends;
mod bowed;
mod closed;
mod cut_wall;
mod round;

pub(super) use cut_wall::wall_feet;

mod seam;
pub(super) use seam::{once, one_run, rip_alone};

mod sharp;
pub(super) use sharp::sharp;

type P3 = [f64; 3];
/// The faces each edge of the part bounds, and its points.
type Edges = [(Vec<u32>, Vec<Vec3>)];
/// A bend's skin: its face, a point on its axis, the axis, its radius.
type Skin = (u32, P3, P3, f64);

/// Two places nearer than this are one (mm), two directions with this sine between them one.
const SAME: f64 = 1e-3;
const ALIKE: f64 = 1e-6;

/// Where a bend ends along its section and a flat sheet goes on, tangent to it.
#[derive(Clone)]
struct Side {
    /// From the axis square to the sheet's outside.
    out: P3,
    /// The sheet's faces outside and inside the bend.
    outer: Vec<usize>,
    inner: Vec<usize>,
}

/// A bend that stops at the corner.
#[derive(Clone)]
struct Arm {
    /// The face it ends on, all it ends on where a cutout has steps or broken edges, the normal where that is one
    /// flat face, and the points of their edges on the bend.
    face: usize,
    faces: Vec<usize>,
    flat: Option<P3>,
    end: Vec<P3>,
    /// A point on the axis, and the way along it into the corner.
    origin: P3,
    w: P3,
    /// Inside and outside radius.
    radii: [f64; 2],
    /// Its inside and its outside face.
    skins: [usize; 2],
    sides: [Side; 2],
}

impl Arm {
    /// It with only `layer` of its sheet.
    fn thinned(&self, layer: relief::Layer) -> Self {
        Self { radii: layer.of(self.radii), ..self.clone() }
    }

    /// It on the part moved by `by`, near the origin, without the digits lost where it lay: of a place read `by` off the origin the last
    /// digits, 8 of the smallest steps there are at that size, say nothing. With them SM10, 14 m off, was refused: what lies inside
    /// both bends is made of two solids whose far ends lie on each other, and whether the kernel makes it hangs on the last digits.
    fn moved(&self, by: P3) -> Self {
        let lost = 8.0 * f64::EPSILON * by.into_iter().fold(1.0_f64, |most, at| most.max(at.abs()));
        let mut steps = 1.0_f64;
        while 10.0 * steps * lost < 1.0 {
            steps *= 10.0;
        }
        let known = |at: f64| (at * steps).round() / steps;
        let place = |at: P3| vadd(at, by).map(known);
        Self { origin: place(self.origin), end: self.end.iter().map(|&at| place(at)).collect(), radii: self.radii.map(known), ..self.clone() }
    }
}

/// Where a corner is made: the parts, the edges of the one it is in and its two bends, all moved by `by` from where they lie.
struct Place<'a> {
    parts: &'a [(&'a str, &'a Body)],
    edges: &'a Edges,
    arms: [&'a Arm; 2],
    by: P3,
}

impl Place<'_> {
    /// `s` with its picks clicked here. (They are read by their faces' and edges' numbers, which stay: how the app finds those
    /// again, [`WeldPick::from_edges`], is not read in a build.)
    fn settings(&self, s: &WeldSettings) -> WeldSettings {
        let mut s = s.clone();
        for pick in s.picks.values_mut().flatten() {
            for at in [&mut pick.point, &mut pick.edge, &mut pick.face].into_iter().flatten() {
                *at = vadd(*at, self.by);
            }
        }
        s
    }

    fn clicks(&self, clicks: &[P3]) -> Vec<P3> {
        clicks.iter().map(|&at| vadd(at, self.by)).collect()
    }
}

/// What `lay` makes in the corner between the bends `arms` of `parts[part]`, made near the origin where the corner lies farther off
/// than it is large ([`home_of`]) and moved back: the kernel refused what is inside both bends of SM10, their ends 1e-10 off, 14 m
/// off the origin, and not near it. What it gives beside the weld must name no place.
fn near_the_origin<T>(
    (parts, part): (&[(&str, &Body)], usize),
    edges: &Edges,
    arms: [&Arm; 2],
    lay: impl FnOnce(&Place) -> Option<(BuiltWeld, T)>,
) -> Option<(BuiltWeld, T)> {
    let Some(home) = home_of(&arms.map(|arm| arm.end.as_slice()).concat()) else {
        return lay(&Place { parts, edges, arms, by: [0.0; 3] });
    };
    let by = vscale(home, -1.0);
    let bodies = parts.iter().map(|(_, body)| moved_body(body, by).ok()).collect::<Option<Vec<Body>>>()?;
    let near: Vec<(&str, &Body)> = parts.iter().zip(&bodies).map(|(&(name, _), body)| (name, body)).collect();
    let there = |points: &[Vec3]| points.iter().map(|&at| Vec3::from(vadd(arr(at), by))).collect::<Vec<Vec3>>();
    let round: Vec<(Vec<u32>, Vec<Vec3>)> = edges.iter().map(|(faces, points)| (faces.clone(), there(points))).collect();
    let [p, q] = arms.map(|arm| arm.moved(by));
    let (built, more) = lay(&Place { parts: &near, edges: &round, arms: [&p, &q], by })?;
    let bodies = built.bodies.iter().map(|body| moved_body(body, home).ok()).collect::<Option<Vec<Body>>>()?;
    // (of all that is told of a corner only the path names places)
    let back = |notice: WeldNotice| match notice {
        WeldNotice::PathCourse { points } => WeldNotice::PathCourse { points: points.into_iter().map(|(on, at)| (on, vadd(at, home))).collect() },
        notice => notice,
    };
    let clear: Vec<bool> = (0..parts.len()).map(|k| k == part).collect();
    keep_clear(&bodies, parts, &clear);
    Some((BuiltWeld { bodies, notices: built.notices.into_iter().map(back).collect() }, more))
}

/// An [`Arm`] with the base known: its section's directions, square to `w`, and how much of it is carried on.
struct Carried<'a> {
    arm: &'a Arm,
    /// From the axis to the base's outside, and along the base away from the bend.
    down: P3,
    along: P3,
    /// How far the bend turns.
    turn: f64,
    /// Along `w`: where the part is whole behind the cut, and where the other bend's base starts.
    start: f64,
    crossing: f64,
    /// How far along the base the cut goes past the bend, and how much wall is carried on with it.
    base: f64,
    wall: f64,
}

/// The two bends' uncut corner: where the walls stand round it (a box's corner from outside), or turn
/// away from it (a box's returns turned outwards).
#[derive(Clone, Copy, PartialEq)]
enum Turned {
    In,
    Out,
}

fn away(p: P3, origin: P3, axis: P3) -> P3 {
    let v = vsub(p, origin);
    vsub(v, vscale(axis, dot(v, axis)))
}

/// The bends that end on `face`. One cutout's wall can be the end of two.
fn arms_on(body: &Body, edges: &Edges, face: usize) -> Vec<Arm> {
    all_arms(body, edges).into_iter().filter(|arm| arm.faces.contains(&face)).collect()
}

/// Which side of each bend is the base: the sheet both turn out of, or the two sheets in one plane
/// where a seam parts them.
fn base_of(p: &Arm, q: &Arm) -> Option<[usize; 2]> {
    if ((p.radii[1] - p.radii[0]) - (q.radii[1] - q.radii[0])).abs() > SAME {
        return None;
    }
    let one_plane = |&[i, j]: &[usize; 2]| {
        let (a, b) = (p.sides[i].out, q.sides[j].out);
        let on = |arm: &Arm, out: P3| vadd(arm.origin, vscale(out, arm.radii[1]));
        dot(a, b) > 1.0 - ALIKE && dot(vsub(on(p, a), on(q, b)), a).abs() < SAME
    };
    [[0, 0], [0, 1], [1, 0], [1, 1]].into_iter().find(one_plane)
}

/// The faces that run through the sheet on side `side` of `arm` from those the bend ends on, one beside the other, each
/// with the place in the list it was reached from; where one that the bend `to` ends on is reached, that one last. Not over
/// the faces `shut`.
fn along_sheet(edges: &Edges, arm: &Arm, side: usize, to: Option<&Arm>, shut: &[usize]) -> Vec<(usize, Option<usize>)> {
    let (own, [r, big]) = (&arm.sides[side], arm.radii);
    // the sheet's two faces, and the skins of the bends on it: a cutout can run along the very line a bend starts at
    let skins = |k: usize| [arm.skins[k]].into_iter().chain(to.map(|a| a.skins[k]));
    let outer: Vec<usize> = own.outer.iter().copied().chain(skins(1)).collect();
    // (a bend sharp inside has no skin there: its two sheets' insides meet in it)
    let pointed = [Some(arm), to].into_iter().flatten().filter(|a| a.radii[0] < SAME);
    let insides = pointed.flat_map(|a| a.sides.iter().flat_map(|s| s.inner.iter().copied()));
    let inner: Vec<usize> = own.inner.iter().copied().chain(skins(0)).chain(insides).collect();
    let round = |f: usize| edges.iter().filter(move |(fs, _)| fs.iter().any(|&g| g as usize == f));
    let beside = |f: usize| round(f).flat_map(|(fs, _)| fs.iter().map(|&g| g as usize)).filter(move |&g| g != f);
    // from the sheet's one face to its other, or, where its edges are broken, between the two (an edge of a face `shut` is
    // no broken one of this sheet: the other wall's outside ends at its bend's end there, as far out as this one is thick)
    let between = |p: &Vec3| (r + SAME..big - SAME).contains(&dot(vsub(arr(*p), arm.origin), own.out));
    let broken = |(fs, ps): &(Vec<u32>, Vec<Vec3>)| !ps.is_empty() && ps.iter().all(between) && !fs.iter().any(|&g| shut.contains(&(g as usize)));
    let through = |f: usize| [&outer, &inner].iter().all(|sheet| beside(f).any(|g| sheet.contains(&g))) || round(f).any(broken);
    let there = |f: usize| to.is_some_and(|a| a.faces.contains(&f));
    let mut reached: Vec<(usize, Option<usize>)> = arm.faces.iter().map(|&f| (f, None)).collect();
    let mut k = 0;
    while let Some(&(f, _)) = reached.get(k) {
        for g in beside(f) {
            if shut.contains(&g) || reached.iter().any(|r| r.0 == g) {
                continue;
            }
            if there(g) {
                reached.push((g, Some(k)));
                return reached;
            }
            if !outer.contains(&g) && !inner.contains(&g) && through(g) {
                reached.push((g, Some(k)));
            }
        }
        k += 1;
    }
    reached
}

/// The faces a cut leaves through the base between both bends' ends, one beside the other. Empty where the ends
/// meet; `None` where a seam parts the base or no such faces lead from one end to the other.
fn cut_through_base(edges: &Edges, [p, q]: [&Arm; 2], [i, j]: [usize; 2]) -> Option<Vec<usize>> {
    let shared = |a: &[usize], b: &[usize]| a.iter().any(|f| b.contains(f));
    let (a, b) = (&p.sides[i], &q.sides[j]);
    if !shared(&a.outer, &b.outer) || !shared(&a.inner, &b.inner) {
        return None;
    }
    if shared(&p.faces, &q.faces) {
        return Some(Vec::new());
    }
    // (a lip's top: over it and round the far sides of the base is no longer a way than past a cutout of many walls)
    let over_lip = |arm: &Arm, wall: &Side| -> Vec<usize> {
        let on_top = |p: &Vec3| vunit(away(arr(*p), arm.origin, arm.w)).is_some_and(|out| dot(out, wall.out) > 1.0 - ALIKE);
        let of_skin = |f: &u32| arm.skins.contains(&(*f as usize));
        let along = edges.iter().filter(|(fs, ps)| wall.outer.is_empty() && !ps.is_empty() && fs.iter().any(of_skin) && ps.iter().all(on_top));
        along.flat_map(|(fs, _)| fs).filter(|f| !of_skin(f)).map(|&f| f as usize).collect()
    };
    let shut = [over_lip(p, &p.sides[1 - i]), over_lip(q, &q.sides[1 - j])].concat();
    let reached = along_sheet(edges, p, i, Some(q), &shut);
    let mut at = reached.last().filter(|last| q.faces.contains(&last.0))?.1;
    let mut way = Vec::new();
    while let Some(&(f, from)) = at.and_then(|k| reached.get(k)) {
        if from.is_some() {
            way.push(f);
        }
        at = from;
    }
    Some(way)
}

/// The points of the edges of `faces`.
fn points_of(edges: &Edges, faces: &[usize]) -> Vec<P3> {
    let has = |fs: &[u32]| fs.iter().any(|&g| faces.contains(&(g as usize)));
    edges.iter().filter(|(fs, _)| has(fs)).flat_map(|(_, ps)| ps.iter().copied().map(arr)).collect()
}

/// Both bends ready to be carried over the corner, how the walls stand there, and how far the cutout
/// goes into the base past the bends. `None` where they are no two bends at one corner.
fn carried<'a>(body: &Body, edges: &Edges, arms: [&'a Arm; 2]) -> Option<([Carried<'a>; 2], Turned, f64)> {
    let sides = base_of(arms[0], arms[1])?;
    let read = |k: usize| {
        let arm = arms[k];
        let (down, wall) = (arm.sides[sides[k]].out, arm.sides[1 - sides[k]].out);
        let turn = dot(down, wall).clamp(-1.0, 1.0).det_acos();
        // (the wall's way out is `down` turned by `turn` away from the base)
        Some((down, vunit(vsub(vscale(down, turn.det_cos()), wall))?, turn))
    };
    let frames = [read(0)?, read(1)?];
    // the walls stand round the corner where each bend runs towards the other's wall
    let across = [dot(arms[0].w, frames[1].1), dot(arms[1].w, frames[0].1)];
    let turned = if across.iter().all(|c| *c < -SAME) {
        Turned::In
    } else if across.iter().all(|c| *c > SAME) {
        Turned::Out
    } else {
        return None;
    };
    let cut = cut_through_base(edges, arms, sides);
    // where the other bend's base starts, along this one's axis
    let crossing = |k: usize| {
        let (arm, other) = (arms[k], arms[1 - k]);
        dot(arm.origin, arm.w) + dot(vsub(other.origin, arm.origin), frames[1 - k].1) / across[k]
    };
    let cut_points = cut.as_deref().map(|faces| points_of(edges, &[faces, &arms[0].faces, &arms[1].faces].concat()));
    let seen = |k: usize| cut_points.as_ref().unwrap_or(&arms[k].end);
    let thick = arms[0].radii[1] - arms[0].radii[0];
    // (a cutout square to both bends is met exactly at its faces, any other a sheet's thickness behind
    // its farthest point: the part is taken off again there)
    let square = |n: P3| arms.iter().any(|a| dot(n, a.w).abs() > 1.0 - ALIKE);
    let flat_square = |&f: &usize| matches!(face_surface(body, f), Some(FaceSurface::Plane { normal, .. }) if square(arr(normal.vec())));
    let cut_square = cut.iter().flatten().all(flat_square);
    let square_end = |a: &Arm| a.flat.is_some_and(|n| dot(n, a.w).abs() > 1.0 - ALIKE);
    let ends_square = arms.iter().all(|a| square_end(a));
    let margin = if cut_square && ends_square && dot(arms[0].w, arms[1].w).abs() < ALIKE { 0.0 } else { thick };
    let least = |k: usize| seen(k).iter().map(|p| dot(*p, arms[k].w)).fold(f64::INFINITY, f64::min);
    let past = |k: usize| {
        // (round the corner only what lies in the base, past the other bend too: that bend's own end, cut
        // aslant, stands out over the base's edge and is no cutout in it; nor is a wall's end that leans in over the base)
        let deep = |p: &P3| dot(vsub(*p, arms[k].origin), frames[k].0) >= arms[k].radii[0] - SAME;
        let in_base = |p: &P3| deep(p) && (turned == Turned::Out || dot(vsub(*p, arms[1 - k].origin), frames[1 - k].1) >= -SAME);
        let seen = |k: usize| seen(k).iter().copied().filter(in_base).collect::<Vec<P3>>();
        let far = |p: &P3| dot(vsub(*p, arms[k].origin), frames[k].1);
        if cut_points.is_some() { seen(k).iter().map(far).fold(0.0, f64::max) } else { 0.0 }
    };
    let (starts, pasts) = ([least(0), least(1)], [past(0), past(1)]);
    // each end faces the corner, the other bend within it: read off the bend's own end, for the cut's faces can run on
    // along the whole sheet (the far sides of a tray, at whose own corner no two bends meet)
    let ends = |k: usize| arms[k].end.iter().map(|p| dot(*p, arms[k].w)).fold(f64::INFINITY, f64::min);
    for k in [0, 1] {
        if !starts[k].is_finite() || ends(k) > crossing(k) + arms[1 - k].radii[1] + SAME {
            return None;
        }
    }
    let deepest = pasts[0].max(pasts[1]);
    // a wall whose bend ends lower than the other's is carried on as high as the other's goes
    let tops = [0, 1].map(|k| arms[k].radii[1] * (1.0 - frames[k].2.det_cos()));
    let make = |k: usize| {
        let (down, along, turn) = frames[k];
        let short = tops[0].max(tops[1]) - tops[k];
        let wall = if short > SAME { short / turn.det_sin() } else { 0.0 };
        // (over a lip, or a wall lower than that, the part takes nothing off again: the sheet starts at the bend's end)
        let on_a_lip = || {
            let arm = arms[k];
            let behind = vadd(arm.origin, vscale(arm.w, ends(k) - margin / 2.0 - dot(arm.origin, arm.w)));
            let start = vadd(behind, vscale(arm.sides[1 - sides[k]].out, f64::midpoint(arm.radii[0], arm.radii[1])));
            let up = vadd(vscale(down, -turn.det_sin()), vscale(along, -turn.det_cos()));
            !body.contains(vadd(start, vscale(up, 0.9 * wall)).into())
        };
        let at_its_end = margin > 0.0 && wall > 0.0 && deepest <= TOUCH && square_end(arms[k]) && on_a_lip();
        Carried {
            arm: arms[k],
            down,
            along,
            turn,
            start: if at_its_end { ends(k) } else { starts[k] - margin },
            crossing: crossing(k),
            base: if deepest > TOUCH { pasts[k] + margin } else { 0.0 },
            wall,
        }
    };
    Some(([make(0), make(1)], turned, deepest))
}

/// The `regions` of a section of `c`'s bend (x from its axis away from the base's outside, y along the
/// base) carried from `from` to `to` along its axis.
fn swept(c: &Carried, outline: Vec<Seg2>, from: f64, to: f64) -> Option<Body> {
    let (o, w) = (c.arm.origin, c.arm.w);
    let up = vscale(c.down, -1.0);
    let frame = Plane { origin: Vec3::from(vsub(o, vscale(w, dot(o, w)))), x: Vec3::from(up), y: Vec3::from(c.along) };
    let (from, to) = if dot(cross(up, c.along), w) > 0.0 { (from, to) } else { (-to, -from) };
    extrude_planar_regions(&frame, &[Region2 { outer: Loop2 { segs: outline }, holes: Vec::new() }], from, to).ok()
}

/// On the section, `radius` from the axis at `turn` from the base's outside, and `on` farther along
/// the wall there.
fn at(radius: f64, turn: f64, on: f64) -> Vec2 {
    let (sin, cos) = (turn.det_sin(), turn.det_cos());
    Vec2::new(-radius * cos + on * sin, -radius * sin - on * cos)
}

fn arc(radius: f64, start: f64, sweep: f64) -> Seg2 {
    Seg2::Arc { center: Vec2::new(0.0, 0.0), radius, start: std::f64::consts::PI + start, sweep }
}

/// [`arc`] round a bend's inside: none where that is sharp.
fn inner_arc(radius: f64, start: f64, sweep: f64) -> Option<Seg2> {
    (radius > SAME).then(|| arc(radius, start, sweep))
}

/// `points` one after the other by lines, those in one place once.
fn lines(points: &[Vec2]) -> impl Iterator<Item = Seg2> + '_ {
    points.windows(2).filter_map(|ab| {
        let [a, b] = *ab else { return None };
        (cad_geom::section_points::square_gap(a, b) > ALIKE).then_some(Seg2::Line { a, b })
    })
}

/// `c`'s sheet over the corner: its base, bend and wall as far as they are carried on.
fn sheet(c: &Carried, to: f64) -> Option<Body> {
    let ([r, big], a) = (c.arm.radii, c.turn);
    let foot = |radius: f64| Vec2::new(-radius, c.base);
    let mut outline = vec![arc(big, 0.0, a)];
    outline.extend(lines(&[at(big, a, 0.0), at(big, a, c.wall), at(r, a, c.wall), at(r, a, 0.0)]));
    outline.extend(inner_arc(r, a, -a));
    outline.extend(lines(&[at(r, 0.0, 0.0), foot(r), foot(big), at(big, 0.0, 0.0)]));
    swept(c, outline, c.start, to)
}

/// All on the axis' side of `c`'s sheet's skin of `radius`, `far` on along base and wall; `ended`, only
/// up to where the wall is carried: past that the other sheet's metal lies in the walls' own seam.
fn within(c: &Carried, radius: f64, far: f64, ended: bool) -> Option<Body> {
    let a = c.turn;
    let mut points = vec![at(radius, a, 0.0)];
    if ended {
        let end = at(radius, a, c.wall);
        points.extend([end, Vec2::new(end.x + far * a.det_cos(), end.y + far * a.det_sin())]);
    } else {
        points.push(at(radius, a, far));
        // (a corner between the wall's far end and the base's, so that the axis' side is all inside)
        let (x, y) = (a.det_sin(), 1.0 - a.det_cos());
        let long = (x * x + y * y).sqrt();
        points.push(Vec2::new(2.0 * far * x / long, 2.0 * far * y / long));
    }
    points.extend([Vec2::new(-radius, far), at(radius, 0.0, 0.0)]);
    let mut outline: Vec<Seg2> = inner_arc(radius, 0.0, a).into_iter().collect();
    outline.extend(lines(&points));
    swept(c, outline, c.start.min(c.crossing) - far, c.crossing + far)
}

/// Both bends' sheets carried on over the corner till they meet, on the metal's side of each one's `limits`: inside
/// both where the walls stand round the corner, outside both where they turn away from it.
fn joined(bends: &[Carried; 2], turned: Turned, far: f64, limits: &[Body]) -> Option<Body> {
    let op = |x: &Body, y: &Body, op: BoolOp| solidcraft_kernel::boolean(x, y, op).ok().flatten();
    let [p, q] = bends;
    let carried_on = |c: &Carried, other: &Carried| match turned {
        Turned::In => sheet(c, c.crossing + far),
        Turned::Out if dot(c.arm.w, other.arm.w).abs() < ALIKE => sheet(c, c.crossing + other.base),
        // (at a corner that is not square the other's sheet ends aslant to this one's way)
        Turned::Out => {
            let long = 2.0 * far;
            let up_to = [[-long, -long], [other.base, -long], [other.base, long], [-long, long]];
            let beside = bowed::prism(bowed::crossing_of(c), [other.along, other.arm.w, other.down], &up_to, [-long, long])?;
            op(&sheet(c, c.crossing + far)?, &beside, BoolOp::Intersect)
        }
    };
    let keep = if turned == Turned::In { BoolOp::Intersect } else { BoolOp::Cut };
    let corner = op(&carried_on(p, q)?, &carried_on(q, p)?, BoolOp::Union)?;
    limits.iter().try_fold(corner, |corner, limit| op(&corner, limit, keep))
}

/// Whether the corner ends where `c`'s wall is carried to: the end of a wall that leans out slopes up into the other's,
/// so both end where their walls do.
fn ended(bends: &[Carried; 2], c: &Carried, turned: Turned) -> bool {
    let square = std::f64::consts::FRAC_PI_2;
    turned == Turned::In && bends.iter().any(|b| b.turn < square - ALIKE) && c.turn < square + ALIKE
}

/// The corner as if it were not cut, less what of it `body` has, in the pieces that lie on a bend's end.
fn uncut(body: &Body, bends: &[Carried; 2], turned: Turned, far: f64) -> Option<Body> {
    let [p, q] = bends;
    let skin = |c: &Carried| if turned == Turned::In { c.arm.radii[1] } else { c.arm.radii[0] };
    let limit = |c: &Carried| within(c, skin(c), far, ended(bends, c, turned));
    missing_of(&joined(bends, turned, far, &[limit(p)?, limit(q)?])?, body, &[p.arm, q.arm])
}

/// What of `corner`, sheets carried on over it, `body` lacks, in the pieces that lie on the end of one of
/// the bends `arms`.
fn missing_of(corner: &Body, body: &Body, arms: &[&Arm]) -> Option<Body> {
    on_the_ends(solidcraft_kernel::boolean(corner, body, BoolOp::Cut).ok().flatten()?, arms)
}

/// The pieces of `fill` that lie on the end of one of the bends `arms`: a bolt hole or a slot beside the corner, reached
/// by the sheets carried on, stays open.
fn on_the_ends(fill: Body, arms: &[&Arm]) -> Option<Body> {
    let pieces = fill.lumps().ok()?;
    if pieces.len() < 2 {
        return Some(fill);
    }
    let on_an_end = |piece: &Body| arms.iter().any(|a| a.end.iter().any(|&e| distance(piece, e) < SAME));
    let mut kept = pieces.into_iter().filter(on_an_end);
    let first = kept.next()?;
    kept.try_fold(first, |all, piece| solidcraft_kernel::boolean(&all, &piece, BoolOp::Union).ok().flatten())
}

/// `flush` under the face asked for: each bend carried on under its own crowned or dished skin
/// ([`relief_half`]) up to the mitre, `flush`'s own metal in the base beside them. `None` unless the
/// bends are alike, square to each other and end square, as far from the corner.
fn faced(flush: &Body, bends: &[Carried; 2], face: ReliefFace, far: f64) -> Option<Body> {
    let op = |x: &Body, y: &Body, op: BoolOp| solidcraft_kernel::boolean(x, y, op).ok().flatten();
    let [p, q] = bends;
    let toe = |c: &Carried| Some(dot(*c.arm.end.first()?, c.arm.w) - c.crossing);
    let toes = [toe(p)?, toe(q)?];
    let near = |x: f64, y: f64| (x - y).abs() < SAME;
    let ends_square = bends.iter().all(|c| c.arm.flat.is_some_and(|n| dot(n, c.arm.w).abs() > 1.0 - ALIKE));
    let alike = near(p.arm.radii[1], q.arm.radii[1]) && (p.turn - q.turn).abs() < ALIKE && near(toes[0], toes[1]);
    if !alike || !ends_square || dot(p.arm.w, q.arm.w).abs() > ALIKE {
        return None;
    }
    // where the axes cross
    let c = vadd(p.arm.origin, vscale(p.arm.w, p.crossing - dot(p.arm.origin, p.arm.w)));
    let (r, toe) = (p.arm.radii[1], f64::midpoint(toes[0], toes[1]));
    let (rise, blended) = match face {
        ReliefFace::Convex(h) => (h, false),
        ReliefFace::Concave(h) => (-h, false),
        ReliefFace::Blended(h) => (h, true),
    };
    let half = |c1: &Carried, c2: &Carried| relief_half(c, [c1.arm.w, c2.arm.w, p.down], r, toe, rise, blended, p.turn);
    let one = half(p, q)?;
    let both = relief::with_its_image(&one, c, vsub(p.arm.w, q.arm.w)).or_else(|| op(&one, &half(q, p)?, BoolOp::Union))?;
    // (inside two sharp bends lies nothing of either half: they only touch in a point there)
    let bent = if p.arm.radii[0] < SAME && q.arm.radii[0] < SAME {
        both
    } else {
        let hollow = op(&within(p, p.arm.radii[0], far, false)?, &within(q, q.arm.radii[0], far, false)?, BoolOp::Intersect)?;
        op(&both, &hollow, BoolOp::Cut)?
    };
    if p.base <= 0.0 && q.base <= 0.0 {
        return Some(bent);
    }
    // the base's own corner, behind both axes
    let frame = Plane { origin: Vec3::from(c), x: Vec3::from(p.arm.w), y: Vec3::from(q.arm.w) };
    let behind = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(-far, 0.0), Vec2::new(-far, -far), Vec2::new(0.0, -far)]);
    let behind = extrude_planar_regions(&frame, &[Region2 { outer: behind, holes: Vec::new() }], -far, far).ok()?;
    op(&bent, &op(flush, &behind, BoolOp::Intersect)?, BoolOp::Union)
}

/// One bend's half of the corner before its skin is cut, for [`relief_half`]: from its end, `toe` along
/// `n` from where the axes cross at `c`, to the mitre, and round the axis from where the wall starts to
/// the base, `turn` further.
pub(super) fn half_corner(c: P3, [n, other, down]: [P3; 3], toe: f64, far: f64, turn: f64) -> Option<Body> {
    let prism = |x: P3, y: P3, points: &[[f64; 2]], along: P3, from: f64, to: f64| {
        let frame = Plane { origin: Vec3::from(c), x: Vec3::from(x), y: Vec3::from(y) };
        let outline = Loop2::polygon(&points.iter().map(|&[x, y]| Vec2::new(x, y)).collect::<Vec<_>>());
        let (from, to) = if dot(cross(x, y), along) > 0.0 { (from, to) } else { (-to, -from) };
        extrude_planar_regions(&frame, &[Region2 { outer: outline, holes: Vec::new() }], from, to).ok()
    };
    if (turn - std::f64::consts::FRAC_PI_2).abs() < ALIKE {
        let apex = if toe < -SAME { vec![[toe, 0.0], [0.0, 0.0]] } else { vec![[toe, toe]] };
        let outline: Vec<[f64; 2]> = apex.into_iter().chain([[far, far], [toe, far]]).collect();
        return prism(n, other, &outline, down, 0.0, far);
    }
    let round = |a: f64| [far * a.det_cos(), far * a.det_sin()];
    let sector = prism(down, other, &[[0.0, 0.0], round(0.0), round(turn / 2.0), round(turn)], n, toe, far)?;
    let (low, high) = (toe - far, 2.0 * far);
    let to_mitre = prism(n, other, &[[low, low], [high, high], [low, high]], down, -high, high)?;
    solidcraft_kernel::boolean(&sector, &to_mitre, BoolOp::Intersect).ok().flatten()
}

/// The crease ([`run`]) of a square corner: its two bends, alike, square and square to each other, end on the two faces picked, one flat face
/// each, no farther from where their axes cross than they reach, with nothing cut deeper. Wherever on those faces the picks are: a wall's end can
/// be one face with its bend's. `None` for any other corner.
pub(super) fn square_run(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<(Vec<P3>, P3, f64)> {
    at_ends(s, parts, |part, edges, [p, q]| {
        let body = parts[part].1;
        let (bends, _, past) = carried(body, edges, [p, q])?;
        let c = bowed::crossing_of(&bends[0]);
        let square = |b: &Carried| {
            let ahead = b.arm.flat.zip(b.arm.end.first()).map(|(n, &end)| dot(vsub(c, end), n));
            let near = ahead.is_some_and(|ahead| (-TOUCH..=b.arm.radii[1]).contains(&ahead));
            near && b.arm.radii[0] > SAME && (b.turn - std::f64::consts::FRAC_PI_2).abs() < ALIKE
        };
        let alike = (p.radii[1] - q.radii[1]).abs() < SAME && dot(p.w, q.w).abs() < ALIKE && bends.iter().all(square);
        let alone = || closed::third(body, edges, [p, q]).is_none() && wall_cuts(body, edges, [p, q]).is_empty();
        if alike && past <= TOUCH && alone() { run_of(body, edges, [p, q]) } else { None }
    })
}

/// Whether an edge or a butt weld is clicked on two walls, each over its bend, beside a cutout that goes on past the bends
/// farther than the sheet is thick: those walls alone are carried on ([`super::notch_pair`]). The end of a wall and of its
/// bend are one face there, so only the place clicked tells which is meant; the corner's fill leaves the walls open.
pub(super) fn walls_clicked(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    if !matches!(s.weld_type.as_str(), "edge" | "butt") {
        return false;
    }
    let two = ["line", "groove"].into_iter().find_map(|g| picked(s, g, parts).ok().filter(|l| l.len() == 2)).unwrap_or_default();
    let [Picked { edge: false, part, index: a, at: Some(on_a) }, Picked { edge: false, part: other, index: b, at: Some(on_b) }] = two[..] else {
        return false;
    };
    if part != other || a == b {
        return false;
    }
    let body = parts[part].1;
    let Some(feet) = wall_feet(body, [a, b]) else { return false };
    if !feet.iter().zip([on_a, on_b]).all(|((foot, down), at)| dot(vsub(at, *foot), *down) < -TOUCH) {
        return false;
    }
    let edges = body.edge_faces_and_points();
    let [p, q] = [a, b].map(|f| arms_on(body, &edges, f));
    let ([p], [q]) = (&p[..], &q[..]) else { return false };
    carried(body, &edges, [p, q]).is_some_and(|(_, _, past)| past > p.radii[1] - p.radii[0] + SAME)
}

/// The corner of `parts[part]` between the two bends `p` and `q` filled as if it were
/// never cut, one body flush with both sheets inside and out, from the base up to where the higher
/// bend's wall starts, and a wall cut above that made whole down to there ([`wall_cuts`]); its face as asked where
/// one can be made, else flush and told. `None` where they are no two bends at one corner, or the kernel makes no such fill. Where a third bend joins their
/// walls, the corner of all three ([`closed`]).
fn corner(s: &WeldSettings, parts: &[(&str, &Body)], part: usize, edges: &Edges, [p, q]: [&Arm; 2], layer: relief::Layer) -> Option<BuiltWeld> {
    let body = parts[part].1;
    // (a wall rolled round the corner, wider than the bends)
    let round = round::at(body, edges, &p.faces);
    if let Some(built) = round.as_ref().and_then(|round| round::corner(s, parts, part, round, layer)) {
        return Some(built);
    }
    let third = closed::third(body, edges, [p, q]);
    if let Some(third) = &third
        && let Some((fill, past, no_ball)) = closed::filled(body, edges, [p, q, third], layer, closed::rounded)
    {
        let mut notices = wide_cut(past, p);
        if no_ball || third.radii[1] > p.radii[1].max(q.radii[1]) + SAME {
            notices.push(WeldNotice::Curved(closed::NO_BALL.to_owned()));
        }
        let fill = {
            let radii = layer.of(p.radii);
            under_its_face(s, radii, BallCorner::highest(radii[1]), fill, &mut notices, |face| closed::faced(body, edges, [p, q, third], layer, face))
        };
        return Some(laid_in(s, parts, part, fill, notices));
    }
    // (four sheets folded round one hole, or more)
    let ring = if third.is_none() { closed::ring(body, edges, [p, q]) } else { None };
    if let Some(ring) = &ring
        && let Some(fill) = closed::all_round(body, edges, &[p, q].into_iter().chain(ring).collect::<Vec<_>>(), layer)
    {
        // shortcut: flush, a raised or hollow face told as not laid; upgrade when such a corner is welded with one
        let mut notices = vec![WeldNotice::Curved(closed::TO_A_POINT.to_owned())];
        if relief_face(s).is_some() {
            notices.push(WeldNotice::CornerFaceFlush);
        }
        return Some(laid_in(s, parts, part, fill, notices));
    }
    let (bends, turned, past) = carried(body, edges, [p, q])?;
    let size = |c: &Carried| 4.0 * c.arm.radii[1] + c.base + c.wall + (c.crossing - c.start).abs();
    // (bends that meet at a narrow angle are carried as much farther to pass each other)
    let along = dot(p.w, q.w);
    let far = 2.0 * (size(&bends[0]) + size(&bends[1])) / (1.0 - along * along).sqrt();
    // (partial penetration: that layer of both sheets carried on, w611)
    let [on_p, on_q] = [p, q].map(|arm| arm.thinned(layer));
    let [a, b] = bends;
    let bends = [Carried { arm: &on_p, ..a }, Carried { arm: &on_q, ..b }];
    let flush = uncut(body, &bends, turned, far)?;
    let walls = wall_cuts(body, edges, [p, q]);
    let mut notices = wide_cut(walls.iter().map(|(_, wall)| wall.high).fold(past, f64::max), p);
    if third.is_some() || closed::turned_away(body, edges, [p, q]) {
        notices.push(WeldNotice::Curved(closed::TWO_ONLY.to_owned()));
    } else if round.is_some() {
        notices.push(WeldNotice::Curved(closed::NO_BALL.to_owned()));
    } else if closed::goes_on(body, edges, [p, q]) {
        notices.push(WeldNotice::Curved(closed::MORE.to_owned()));
    }
    if bends.iter().any(|c| c.wall > SAME && rolled_on(body, edges, c)) {
        notices.push(WeldNotice::Curved(ROLLED_ON.to_owned()));
    }
    let [p, q] = [&on_p, &on_q];
    // (where the sheets turn away from the corner, the bends' inside is what stands out there)
    let standing = |a: &Arm| {
        let [r, big] = a.radii;
        if turned == Turned::In { a.radii } else { [2.0 * r - big, r] }
    };
    let laid = |face: ReliefFace| {
        let plain = if turned == Turned::In { faced(&flush, &bends, face, far) } else { None };
        plain.or_else(|| bowed::faced(body, &flush, &bends, turned, face, far))
    };
    let face = relief_face(s).and_then(|_| {
        let (face, told) = fitted(s, [standing(p), standing(q)], bowed::reach(&bends, turned)?);
        Some((face.map_or_else(|| Some(flush.clone()), laid)?, told))
    });
    let fill = match face {
        Some((faced, told)) => {
            notices.extend(told);
            faced
        }
        None => {
            if relief_face(s).is_some() {
                notices.push(WeldNotice::CornerFaceFlush);
            }
            flush
        }
    };
    let whole = |fill: Body, (k, wall): &(usize, WallCut)| wall.filled(body, &fill, &bends[*k]);
    let fill = if walls.is_empty() {
        fill
    } else {
        // (a piece of a wall over the cutout stands on the corner's fill, a hole beside it on nothing)
        let all = walls.iter().try_fold(fill.clone(), whole).and_then(|all| on_the_ends(all, &[p, q]));
        all.unwrap_or_else(|| {
            notices.push(WeldNotice::Curved(WALL_OPEN.to_owned()));
            fill
        })
    };
    Some(laid_in(s, parts, part, fill, notices))
}

/// Told where the kernel does not carry a wall on over the cutout in it.
const WALL_OPEN: &str = "The cutout in this corner goes on up a wall, and the weld could not be laid in it there: it ends where the walls start.";

/// Told where a rolled wall is carried on past its bend, up to where a higher bend beside it ends.
const ROLLED_ON: &str = "The wall beside this corner is rolled. Up to where the higher bend ends, the weld carries it on straight, not along its curve: \
     check the weld against that wall.";

/// Whether the wall that `c`'s bend goes on into is rolled: another cylinder beside it, its axis along the bend's.
fn rolled_on(body: &Body, edges: &Edges, c: &Carried) -> bool {
    let outside = c.arm.skins[1];
    let beside = edges.iter().filter(|(fs, _)| fs.iter().any(|&f| f as usize == outside)).flat_map(|(fs, _)| fs);
    beside.into_iter().any(|&f| match face_surface(body, f as usize) {
        Some(FaceSurface::Cylinder { origin, axis, .. }) => {
            let (off, turned) = (away(arr(origin), c.arm.origin, c.arm.w), cross(arr(axis.vec()), c.arm.w));
            dot(turned, turned) < ALIKE * ALIKE && dot(off, off) > SAME * SAME
        }
        _ => false,
    })
}

/// What is told of a cutout that goes `past` the bends into the sheet of `arm`.
fn wide_cut(past: f64, arm: &Arm) -> Vec<WeldNotice> {
    let sheet = arm.radii[1] - arm.radii[0];
    if past > sheet + SAME { vec![WeldNotice::WideCornerCut { past, sheet }] } else { Vec::new() }
}

/// `flush`, a corner with a round piece in its middle, under the face that `s` asks for as `laid` makes it, as high as asked
/// but no higher than `closes`, or as deep as the sheet between `radii` leaves; what is told of it goes to `notices`.
fn under_its_face(
    s: &WeldSettings,
    [r, big]: [f64; 2],
    closes: f64,
    flush: Body,
    notices: &mut Vec<WeldNotice>,
    laid: impl FnOnce(ReliefFace) -> Option<Body>,
) -> Body {
    if relief_face(s).is_none() {
        return flush;
    }
    let (face, told) = relief::fitted_to(s, big - r, closes);
    let Some(faced) = face.map_or_else(|| Some(flush.clone()), laid) else {
        notices.push(WeldNotice::CornerFaceFlush);
        return flush;
    };
    notices.extend(told);
    faced
}

/// The weld `s` that is `fill`, known clear of the part `parts[part]` it lies in.
fn laid_in(s: &WeldSettings, parts: &[(&str, &Body)], part: usize, fill: Body, mut notices: Vec<WeldNotice>) -> BuiltWeld {
    if wants_passes(s) {
        notices.push(WeldNotice::PassesNotShown);
    }
    let clear: Vec<bool> = (0..parts.len()).map(|k| k == part).collect();
    keep_clear(std::slice::from_ref(&fill), parts, &clear);
    BuiltWeld { bodies: vec![fill], notices }
}

/// Where the picks of `s` that `named` takes were clicked, in the order they are read.
pub(super) fn clicks(s: &WeldSettings, parts: &[(&str, &Body)], named: impl Fn(&Picked) -> bool) -> Vec<P3> {
    let all = ["line", "area", "groove"].iter().filter_map(|k| picked_as_saved(s, k, parts).ok()).flatten();
    all.filter(named).filter_map(|p| p.at).collect()
}

/// How far `click` is from the skins of the bends `arms` of `body` and of their sheets, and where on them: the bends'
/// inside, then their outside.
fn skins_at(body: &Body, arms: &[&Arm], click: P3) -> Option<[(f64, P3); 2]> {
    let near = |k: usize| {
        let flats = |s: &Side| if k == 0 { s.inner.clone() } else { s.outer.clone() };
        let skin: Vec<usize> = arms.iter().flat_map(|a| a.sides.iter().flat_map(flats).chain([a.skins[k]])).collect();
        body.closest_to_point(&skin, &[], click).ok().flatten().map(|c| (c.distance, c.to))
    };
    Some([near(0)?, near(1)?])
}

/// Whether the inner skins of the bends `arms` of `body` were clicked, or their outer ones: the skin nearest to a click;
/// of `clicks` that disagree the first decides. `None` where none is nearer to one skin than to the other.
fn side_clicked(body: &Body, arms: &[&Arm], clicks: &[P3]) -> Option<bool> {
    clicks.iter().find_map(|&click| {
        let [inner, outer] = skins_at(body, arms, click)?;
        ((inner.0 - outer.0).abs() >= SAME).then_some(inner.0 < outer.0)
    })
}

/// Whether the weld `s` lies on the inner skins of the bends `arms`: as its picks saved it, the first that tells a side
/// ([`WeldSettings::corner_sides`]; [`for_corner`] keeps those of one corner), wherever their points are by now; saved
/// nowhere, as clicked ([`side_clicked`]).
fn side_laid(s: &WeldSettings, body: &Body, arms: &[&Arm], turned: Turned, clicks: &[P3]) -> Option<bool> {
    let around = turned == Turned::In;
    let mut words = s.corner_sides.iter().map(String::as_str).filter(|word| !word.is_empty());
    let first = words.clone().next();
    match words.find(|word| *word != "middle").or(first) {
        Some("inside") => Some(around),
        Some("outside") => Some(!around),
        Some(_) => None,
        None => side_clicked(body, arms, clicks),
    }
}

/// A point clicked on the bends' `inner` skins or their outer ones, and the places on that skin and on the other nearest
/// to it; where every click lies nearer to the other skin, the place on this one nearest to the first.
fn at_side(body: &Body, arms: &[&Arm], inner: bool, clicks: &[P3]) -> Option<(P3, [P3; 2])> {
    let mut near = clicks.iter().filter_map(|&click| {
        let [i, o] = skins_at(body, arms, click)?;
        Some(if inner { (click, i, o) } else { (click, o, i) })
    });
    let first = near.clone().next()?;
    let on_it = near.find(|(_, here, there)| there.0 - here.0 >= SAME);
    let (at, here, there) = on_it.unwrap_or((first.1.1, first.1, first.2));
    Some((at, [here.1, there.1]))
}

/// A pick on a corner's faces: its place among all the picks of its weld, as [`WeldSettings::corner_sides`] counts them,
/// where it was clicked, and whether that is on the corner's cutout ([`Corner::has`]).
type Click = (usize, P3, bool);

/// The picks of `s` on the faces of `corner`, those on its cutout first. A bend's end can be one face with its wall's:
/// a pick there is the corner's too, though a move of the part has put its point up on the wall.
fn picks_on(s: &WeldSettings, parts: &[(&str, &Body)], edges: &Edges, arms: &[Arm], corner: &Corner) -> Vec<Click> {
    let mut found: Vec<Click> = Vec::new();
    for k in ["line", "area", "groove"] {
        let before: usize = s.picks.iter().take_while(|(group, _)| group.as_str() != k).map(|(_, picks)| picks.len()).sum();
        let places = s.picks.get(k).into_iter().flatten().enumerate().filter(|(_, p)| p.point.is_none()).map(|(i, _)| before + i);
        for (place, p) in places.zip(picked_as_saved(s, k, parts).unwrap_or_default()) {
            let faces = faces_picked(edges, &p);
            if let Some(at) = p.at.filter(|_| faces.iter().any(|f| corner.faces.contains(f))) {
                found.push((place, at, faces.iter().any(|&f| corner.has(arms, f, p.at))));
            }
        }
    }
    found.sort_by_key(|click| !click.2);
    found
}

/// Where the `picks` on a corner's cutout were clicked.
fn on_cutout(picks: &[Click]) -> Vec<P3> {
    picks.iter().filter(|click| click.2).map(|click| click.1).collect()
}

/// The side saved for the pick at `place` among those of `s`; one word alone is every pick's.
fn word_of(s: &WeldSettings, place: usize) -> Option<&String> {
    let word = if s.corner_sides.len() == 1 { s.corner_sides.first() } else { s.corner_sides.get(place) };
    word.filter(|word| !word.is_empty())
}

/// `s` with the sides saved for `picks`, one corner's, alone.
fn for_corner(s: &WeldSettings, picks: &[Click]) -> WeldSettings {
    WeldSettings { corner_sides: picks.iter().filter_map(|click| word_of(s, click.0).cloned()).collect(), ..s.clone() }
}

/// Whether the weld `s` lies on a side of a corner's sheet that is saved: a butt weld, on either side. (With full
/// penetration it is the side it was clicked on, should it be partial one day.)
fn has_a_side(s: &WeldSettings) -> bool {
    let butt = |s: &WeldSettings| s.weld_type == "butt";
    butt(s) || s.sides_apart().is_some_and(|(_, other)| butt(&other))
}

/// What `read` gives for every corner between bends that the picks of `s` name, in the order they name them: `s` for that
/// corner alone ([`for_corner`]), the part, the corner's bends, how the walls stand and the picks on it. Nothing for a
/// weld that lies on no side ([`has_a_side`]).
fn each_corner<T>(s: &WeldSettings, parts: &[(&str, &Body)], read: impl Fn(&WeldSettings, &Body, &[&Arm], Turned, &[Click]) -> T) -> Vec<T> {
    if !has_a_side(s) {
        return Vec::new();
    }
    let Some(Named { part, edges, arms, corners, rest }) = named(s, parts) else { return round::each(s, parts, None, read) };
    let body = parts[part].1;
    let one = |corner: &Corner| {
        let pair = corner.bends.map(|k| &arms[k]);
        let turned = carried(body, &edges, pair).map_or(Turned::In, |(_, turned, _)| turned);
        let picks = picks_on(s, parts, &edges, &arms, corner);
        let (others, rolled) = (closed::others(body, &edges, pair), round::sheet_at(body, &edges, pair[0]));
        let round: Vec<&Arm> = pair.into_iter().chain(&others).chain(&rolled).collect();
        read(&for_corner(s, &picks), body, &round, turned, &picks)
    };
    let mut all: Vec<T> = corners.iter().map(one).collect();
    // (a hole through a rolled corner's ring, picked beside them)
    if !rest.is_empty() {
        all.extend(round::each(s, parts, Some(&rest), read));
    }
    all
}

/// One of [`crate::weld::CORNER_SIDES`]: the side of the corner that the bends' `inner` skins are, or their outer ones.
fn side_word(inner: Option<bool>, turned: Turned) -> String {
    match inner {
        None => "middle",
        Some(inner) if inner == (turned == Turned::In) => "inside",
        Some(_) => "outside",
    }
    .to_owned()
}

/// `words`, or none where not one of them is any.
fn some_word(mut words: Vec<String>) -> Vec<String> {
    if words.iter().all(String::is_empty) {
        words.clear();
    }
    words
}

/// The picks of `s` that [`WeldSettings::corner_sides`] counts, each with its group.
fn counted(s: &WeldSettings) -> impl Iterator<Item = (&str, &WeldPick)> {
    s.picks.iter().filter(|(group, _)| group.as_str() != "start").flat_map(|(group, picks)| picks.iter().map(move |pick| (group.as_str(), pick)))
}

/// The side `s` saved for the pick `pick` of its group `group`, empty for none; `None` where it has no such pick.
fn word_for(s: &WeldSettings, group: &str, pick: &WeldPick) -> Option<String> {
    let same = |a: &WeldPick, b: &WeldPick| (&a.body, a.index, a.edge, a.face) == (&b.body, b.index, b.edge, b.face);
    let place = counted(s).position(|(g, p)| g == group && same(p, pick))?;
    Some(word_of(s, place).cloned().unwrap_or_default())
}

/// Whether the butt weld `s` is asked on the inside of a corner it names, its Other side read too. Picks that tell no side
/// of it ask for the inside by Other side alone.
pub(super) fn asked_inside(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    let inside = each_corner(s, parts, |own, body, arms, turned, picks| {
        let inner = side_laid(own, body, arms, turned, &on_cutout(picks));
        inner.is_some_and(|inner| inner == (turned == Turned::In)) != (s.side == "other")
    });
    inside.contains(&true)
}

/// How two butt welds lie in the corners between bends that both name ([`corners_meet`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CornerMeet {
    /// Level with different skins of the sheet, together no deeper than it is thick.
    Apart,
    /// Level with one skin of it.
    SameSkin,
    /// Level with different skins, one running into the other.
    TooDeep,
}

/// A corner a weld fills: the faces its two bends end on, and from where to where through the sheet, from the bends'
/// inside.
type Filled = ([usize; 2], Vec<[f64; 2]>);

/// The corners the butt weld `s` fills. `None` where it names none, or welds a seam beside them.
fn fills(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Vec<Filled>> {
    if named(s, parts).is_some_and(|named| !named.rest.is_empty()) {
        return None;
    }
    Some(each_corner(s, parts, |own, body, arms, turned, picks| {
        let mut ends = [0, 1].map(|i| arms.get(i).map_or(usize::MAX, |arm| arm.face));
        ends.sort_unstable();
        let sheet = arms.first().map_or(0.0, |arm| arm.radii[1] - arm.radii[0]);
        let clicks = on_cutout(picks);
        let halves = own.sides_apart().map_or_else(|| vec![own.clone()], |(arrow, other)| vec![arrow, other]);
        let laid = halves.iter().flat_map(|half| layers(half, body, arms, turned, &clicks).0);
        (ends, laid.map(|(layer, _)| layer.of([0.0, sheet])).collect())
    }))
}

/// How the butt welds `a` and `b` lie in the corners between bends that both name, the worst of them: two can fill one
/// corner from both skins of its sheet. `None` where they name no common corner, or either welds a seam beside its own.
pub fn corners_meet(a: &WeldSettings, b: &WeldSettings, parts: &[(&str, &Body)]) -> Option<CornerMeet> {
    fn part(s: &WeldSettings) -> Option<&str> {
        s.picks.values().flatten().find_map(|p| p.body.as_deref())
    }
    if part(a) != part(b) {
        return None;
    }
    let (one, two) = (fills(a, parts)?, fills(b, parts)?);
    let mut met: Vec<CornerMeet> = Vec::new();
    for (ends, mine) in &one {
        for theirs in two.iter().filter(|(at, _)| at == ends).flat_map(|(_, theirs)| theirs) {
            met.extend(mine.iter().map(|[lo, hi]| {
                let [from, to] = theirs;
                if hi.min(*to) - lo.max(*from) <= ALIKE {
                    CornerMeet::Apart
                } else if (lo - from).abs() < SAME || (hi - to).abs() < SAME {
                    CornerMeet::SameSkin
                } else {
                    CornerMeet::TooDeep
                }
            }));
        }
    }
    [CornerMeet::SameSkin, CornerMeet::TooDeep, CornerMeet::Apart].into_iter().find(|how| met.contains(how))
}

/// What the weld `s` saves as its [`WeldSettings::corner_sides`]: for each pick the side saved, else, on a corner it
/// fills, the one its corner has saved, else the one it was clicked on. Empty for a weld that is no butt weld.
pub fn corner_sides(s: &WeldSettings, parts: &[(&str, &Body)]) -> Vec<String> {
    if !has_a_side(s) {
        return Vec::new();
    }
    let mut words: Vec<String> = (0..counted(s).count()).map(|place| word_of(s, place).cloned().unwrap_or_default()).collect();
    let read = each_corner(s, parts, |own, body, arms, turned, picks| -> Vec<(usize, String)> {
        let side = |at: P3| if own.corner_sides.is_empty() { side_clicked(body, arms, &[at]) } else { side_laid(own, body, arms, turned, &[]) };
        picks.iter().filter(|click| click.2).map(|&(place, at, _)| (place, side_word(side(at), turned))).collect()
    });
    for (place, word) in read.into_iter().flatten() {
        if let Some(own) = words.get_mut(place).filter(|own| own.is_empty()) {
            *own = word;
        }
    }
    some_word(words)
}

/// [`corner_sides`] of `s`, which takes the place of the welds `was` on the same `parts`: a pick sent back as one of them
/// has it keeps its side, wherever its point is by now. A new click on a corner sets the side of all its picks anew.
pub fn corner_sides_kept(s: &WeldSettings, was: &[WeldSettings], parts: &[(&str, &Body)]) -> Vec<String> {
    let saved = |(group, pick): (&str, &WeldPick)| was.iter().find_map(|w| word_for(w, group, pick));
    if !has_a_side(s) {
        return Vec::new();
    }
    let mut words: Vec<Option<String>> = counted(s).map(saved).collect();
    let anew = each_corner(s, parts, |_, body, arms, turned, picks| {
        let fresh: Vec<Click> = picks.iter().filter(|click| words.get(click.0).is_some_and(Option::is_none)).copied().collect();
        let clicks = on_cutout(&fresh);
        let word = if clicks.is_empty() { None } else { Some(side_word(side_clicked(body, arms, &clicks), turned)) };
        (picks.iter().map(|click| click.0).collect::<Vec<usize>>(), word)
    });
    for (places, word) in anew {
        let Some(word) = word else { continue };
        for place in places {
            if let Some(own) = words.get_mut(place) {
                *own = Some(word.clone());
            }
        }
    }
    some_word(words.into_iter().map(Option::unwrap_or_default).collect())
}

/// The layers the weld `s` fills the corner of the bends `arms` of `body` in, clicked at `clicks`: the one place that
/// chooses the side ([`side_laid`], [`relief::layers`]). For two bends, and for three with no seam. Under an open seam it is
/// filled from its root, wherever it is clicked ([`relief::from_root`], W962h).
fn layers(s: &WeldSettings, body: &Body, arms: &[&Arm], turned: Turned, clicks: &[P3]) -> relief::Asked {
    let sheet = arms.first().map_or(0.0, |a| a.radii[1] - a.radii[0]);
    if let Some(deep) = relief::depth_asked(s)
        && let [p, q, ..] = arms
        && let Some(thick) = seam::from_root(body, [p, q], deep)
    {
        return relief::from_root(s, sheet, [deep, thick]);
    }
    // (read for a partial depth alone)
    let inner = relief::depth_asked(s).and_then(|_| side_laid(s, body, arms, turned, clicks));
    relief::layers(s, sheet, inner, turned == Turned::In)
}

/// [`corner`] in each layer the weld is asked in ([`layers`]), made [`near_the_origin`].
fn corner_in_layers(s: &WeldSettings, parts: &[(&str, &Body)], part: usize, edges: &Edges, pair: [&Arm; 2], clicks: &[P3]) -> Option<BuiltWeld> {
    let lay = |at: &Place| Some((corner_in_layers_at(&at.settings(s), at, part, &at.clicks(clicks))?, ()));
    near_the_origin((parts, part), edges, pair, lay).map(|(built, ())| built)
}

fn corner_in_layers_at(s: &WeldSettings, at: &Place, part: usize, clicks: &[P3]) -> Option<BuiltWeld> {
    let Place { parts, edges, arms: pair, .. } = *at;
    let body = parts[part].1;
    let (_, turned, _) = carried(body, edges, pair)?;
    // (the side is read for a partial depth alone)
    let others = relief::depth_asked(s).map(|_| closed::others(body, edges, pair)).unwrap_or_default();
    let rolled = relief::depth_asked(s).and_then(|_| round::sheet_at(body, edges, pair[0]));
    let arms: Vec<&Arm> = pair.into_iter().chain(&others).chain(&rolled).collect();
    relief::in_layers(layers(s, body, &arms, turned, clicks), |own, layer| corner(own, parts, part, edges, pair, layer))
}

/// Where a butt weld with partial penetration in a corner's cutout lies as clicked, and the way out of the metal on that
/// side: where its symbol's arrow points from, so that its arrow side is the side clicked (Other side is then across
/// the sheet, as it is built). `None` for any other weld, where the clicks tell no side, and under an open seam, where the side
/// clicked says nothing (W962h).
pub(crate) fn clicked_from(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<(P3, P3)> {
    let (at, [here, there]) = skins_clicked(s, parts)?;
    Some((at, vunit(vsub(here, there))?))
}

/// Where the weld of [`clicked_from`] was clicked, and the places nearest to it on the skin of that side and on the one
/// across the sheet.
pub(super) fn skins_clicked(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<(P3, [P3; 2])> {
    let deep = relief::depth_asked(s)?;
    let picks: Vec<Picked> = ["line", "area", "groove"].iter().filter_map(|k| picked_as_saved(s, k, parts).ok()).flatten().collect();
    let part = picks.first()?.part;
    if picks.iter().any(|p| p.part != part) {
        return None;
    }
    let body = parts[part].1;
    let edges = body.edge_faces_and_points();
    let arms = all_arms(body, &edges);
    let named = picks.iter().find_map(|p| corner_named(body, &edges, &arms, &faces_picked(&edges, p), p.at));
    let Some(corner) = named else { return round::skins_clicked(s, parts) };
    let pair = corner.bends.map(|k| &arms[k]);
    let (_, turned, _) = carried(body, &edges, pair)?;
    if seam::from_root(body, pair, deep).is_some() {
        return None;
    }
    let at = clicks_on(s, parts, &edges, &arms, &corner);
    let s = &for_corner(s, &picks_on(s, parts, &edges, &arms, &corner));
    let (others, rolled) = (closed::others(body, &edges, pair), round::sheet_at(body, &edges, pair[0]));
    let round: Vec<&Arm> = pair.into_iter().chain(&others).chain(&rolled).collect();
    at_side(body, &round, side_laid(s, body, &round, turned, &at)?, &at)
}

/// Whether the pick `p` alone names a corner between bends ([`Corner::has`]).
pub(super) fn names_a_corner(parts: &[(&str, &Body)], p: &Picked) -> bool {
    let body = parts[p.part].1;
    let edges = body.edge_faces_and_points();
    let (faces, arms) = (faces_picked(&edges, p), all_arms(body, &edges));
    let beside = |f: usize| edges.iter().any(|(fs, _)| fs.iter().any(|&g| g as usize == f) && fs.iter().any(|&g| faces.contains(&(g as usize))));
    let near = (0..arms.len()).filter(|&k| beside(arms[k].face));
    near.filter_map(|k| corner_at(body, &edges, &arms, k)).any(|c| faces.iter().any(|&f| c.has(&arms, f, p.at)))
}

/// Whether the picks `a` and `b` lie on the cutout of one and the same corner between bends.
pub(super) fn one_corner(parts: &[(&str, &Body)], a: &Picked, b: &Picked) -> bool {
    if a.part != b.part {
        return false;
    }
    let body = parts[a.part].1;
    let edges = body.edge_faces_and_points();
    let arms = all_arms(body, &edges);
    let on = |c: &Corner, p: &Picked| faces_picked(&edges, p).iter().any(|&f| c.has(&arms, f, p.at));
    (0..arms.len()).filter_map(|k| corner_at(body, &edges, &arms, k)).any(|c| on(&c, a) && on(&c, b))
}

/// Whether the seam between the faces `seam` of `part` runs up from a corner between bends, from the one the pick `at`
/// lies on where that is given: its two faces are the sheets of the walls on the corner's two bends, or beside them
/// (the walls' ends).
pub(super) fn runs_up_from(parts: &[(&str, &Body)], part: usize, seam: [usize; 2], at: Option<&Picked>) -> bool {
    let body = parts[part].1;
    let edges = body.edge_faces_and_points();
    let arms = all_arms(body, &edges);
    let meant = |c: &Corner| at.is_none_or(|p| faces_picked(&edges, p).iter().any(|&f| c.has(&arms, f, p.at)));
    let between_walls = |c: &Corner| {
        let [p, q] = c.bends.map(|k| &arms[k]);
        let Some([i, j]) = base_of(p, q) else { return false };
        let on = |f: usize, wall: &Side| {
            let sheet = |f: usize| wall.outer.contains(&f) || wall.inner.contains(&f);
            sheet(f) || edges.iter().any(|(fs, _)| fs.iter().any(|&g| g as usize == f) && fs.iter().any(|&g| sheet(g as usize)))
        };
        let (one, two) = (&p.sides[1 - i], &q.sides[1 - j]);
        let [f, g] = seam;
        (on(f, one) && on(g, two)) || (on(g, one) && on(f, two))
    };
    (0..arms.len()).filter_map(|k| corner_at(body, &edges, &arms, k)).any(|c| meant(&c) && between_walls(&c))
}

/// The faces a pick is on: its own, or its edge's.
fn faces_picked(edges: &Edges, p: &Picked) -> Vec<usize> {
    if p.edge { edges.get(p.index).map_or(Vec::new(), |(fs, _)| fs.iter().map(|&f| f as usize).collect()) } else { vec![p.index] }
}

/// The [`clicks`] of the picks that name `corner`.
fn clicks_on(s: &WeldSettings, parts: &[(&str, &Body)], edges: &Edges, arms: &[Arm], corner: &Corner) -> Vec<P3> {
    clicks(s, parts, |p| faces_picked(edges, p).iter().any(|&f| corner.has(arms, f, p.at)))
}

/// A corner a pick names: its two bends (their places in [`all_arms`]) and the faces round its cutout.
struct Corner {
    bends: [usize; 2],
    faces: Vec<usize>,
    /// Whether other bends join their walls, or a wall rolled round it: no seam runs up from it.
    closed: bool,
    /// The way out through the base, how far along it the base's outside lies, and the sheet's thickness.
    down: P3,
    outside: f64,
    sheet: f64,
    /// How far the cutout goes up the walls, each with the place of its bend in `bends`.
    walls: Vec<(usize, WallCut)>,
}

impl Corner {
    /// Whether `at` on the face `face` lies on this corner's cutout: on a bend's end, on the base's
    /// thickness, or on a wall's as far up as it goes. Its faces can run on up the walls' ends, which are the walls'
    /// seam, where there is one.
    fn has(&self, arms: &[Arm], face: usize, at: Option<P3>) -> bool {
        let Some(at) = at else { return self.faces.contains(&face) };
        if self.walls.iter().any(|(k, wall)| wall.has(&arms[self.bends[*k]], face, at)) {
            return true;
        }
        let on_base = (-TOUCH..=self.sheet + TOUCH).contains(&(self.outside - dot(at, self.down)));
        let on_bend = |arm: &Arm| {
            let out = away(at, arm.origin, arm.w);
            let far = dot(out, out).sqrt();
            let middle = vunit(vadd(arm.sides[0].out, arm.sides[1].out));
            // (within half the turn of its middle)
            let half = dot(arm.sides[0].out, arm.sides[1].out).clamp(-1.0, 1.0).det_acos() / 2.0;
            (arm.radii[0] - TOUCH..=arm.radii[1] + TOUCH).contains(&far) && middle.is_some_and(|m| dot(out, m) >= far * (half + SAME).det_cos())
        };
        self.faces.contains(&face) && (self.closed || on_base || self.bends.iter().any(|&k| on_bend(&arms[k])))
    }
}

/// The corner beside the end of bend `one`: with the nearest other bend that carries on into it.
fn corner_at(body: &Body, edges: &Edges, arms: &[Arm], one: usize) -> Option<Corner> {
    let p = &arms[one];
    let apart = |q: &Arm| {
        let gaps = p.end.iter().flat_map(|a| q.end.iter().map(move |b| vsub(*a, *b)));
        gaps.map(|v| dot(v, v)).fold(f64::INFINITY, f64::min)
    };
    let beside = (0..arms.len()).filter(|&k| k != one && base_of(p, &arms[k]).is_some());
    let mut others: Vec<(f64, usize)> = beside.map(|k| (apart(&arms[k]), k)).collect();
    others.sort_by(|a, b| a.0.total_cmp(&b.0));
    others.into_iter().find_map(|(_, other)| {
        let q = &arms[other];
        let (bends, _, _) = carried(body, edges, [p, q])?;
        let mut faces = cut_through_base(edges, [p, q], base_of(p, q)?).unwrap_or_default();
        faces.extend(seam::ledges(edges, [p, q]));
        faces.extend(p.faces.iter().chain(&q.faces));
        let third = closed::third(body, edges, [p, q]);
        if let Some(g) = &third {
            let cut = |a: &Arm| cut_through_base(edges, [a, g], base_of(a, g)?);
            faces.extend([p, q].into_iter().filter_map(cut).flatten().chain(g.faces.iter().copied()));
        }
        let ring = if third.is_none() { closed::ring(body, edges, [p, q]) } else { None };
        faces.extend(ring.iter().flatten().flat_map(|g| g.faces.iter().copied()));
        let walls = wall_cuts(body, edges, [p, q]);
        faces.extend(walls.iter().flat_map(|(_, wall)| &wall.faces));
        let (down, sheet) = (bends[0].down, p.radii[1] - p.radii[0]);
        let closed = third.is_some() || ring.is_some() || round::at(body, edges, &p.faces).is_some();
        Some(Corner { bends: [one, other], faces, closed, down, outside: dot(p.origin, down) + p.radii[1], sheet, walls })
    })
}

/// The corner on whose cutout a pick on `faces`, clicked at `at`, lies: that of a bend that ends on them or beside
/// them, else of one whose cutout runs on so far through its sheets (the middle of one drawn by hand).
fn corner_named(body: &Body, edges: &Edges, arms: &[Arm], faces: &[usize], at: Option<P3>) -> Option<Corner> {
    let has = |c: &Corner| faces.iter().any(|&f| c.has(arms, f, at));
    let beside =
        |f: usize| edges.iter().any(|(fs, _)| fs.iter().any(|&g| g as usize == f) && faces.iter().any(|&g| fs.iter().any(|&h| h as usize == g)));
    let near: Vec<bool> = arms.iter().map(|arm| arm.faces.iter().any(|&f| faces.contains(&f) || beside(f))).collect();
    // (from a sheet's one face to its other)
    let through = |s: &Side| [&s.outer, &s.inner].iter().all(|sheet| sheet.iter().any(|&f| beside(f)));
    let run_on = |k: &usize| !near[*k] && arms[*k].sides.iter().any(through);
    let ends = (0..arms.len()).filter(|&k| near[k]).chain((0..arms.len()).filter(run_on));
    ends.filter_map(|k| corner_at(body, edges, arms, k)).find(has)
}

/// The groups a corner's picks are saved in.
const GROUPS: [&str; 3] = ["line", "area", "groove"];

/// What a weld's picks name on the one part they lie on ([`named`]).
struct Named<'a> {
    part: usize,
    edges: Vec<(Vec<u32>, Vec<Vec3>)>,
    arms: Vec<Arm>,
    corners: Vec<Corner>,
    /// The picks that name no corner, each with its group.
    rest: Vec<(&'static str, &'a WeldPick)>,
}

/// The corners between bends that the picks name, any number of them and by any face or edge of the
/// cutout (a bend's end, its rim, the edge the two ends meet in, a wall of the cutout in the base: one
/// is enough). `None` where no pick names such a corner or the picks lie on two parts.
fn named<'a>(s: &'a WeldSettings, parts: &[(&str, &Body)]) -> Option<Named<'a>> {
    let mut picks: Vec<(&'static str, &'a WeldPick, Picked)> = Vec::new();
    for k in GROUPS {
        let Some(saved) = s.picks.get(k) else { continue };
        if saved.iter().any(|p| p.point.is_some()) {
            return None;
        }
        picks.extend(saved.iter().zip(picked(s, k, parts).ok()?).map(|(w, p)| (k, w, p)));
    }
    let part = picks.first()?.2.part;
    if picks.iter().any(|p| p.2.part != part) {
        return None;
    }
    let body = parts[part].1;
    let edges = body.edge_faces_and_points();
    let on: Vec<Vec<usize>> = picks.iter().map(|(_, _, p)| faces_picked(&edges, p)).collect();
    // (no bend near a pick: another weld's)
    if !near_round(body, &edges, &on.concat()) {
        return None;
    }
    let arms = all_arms(body, &edges);
    let mut corners: Vec<Corner> = Vec::new();
    let mut rest = Vec::new();
    for (pick, faces) in picks.iter().zip(&on) {
        if corners.iter().any(|c| faces.iter().any(|&f| c.has(&arms, f, pick.2.at))) {
            continue;
        }
        match corner_named(body, &edges, &arms, faces, pick.2.at) {
            Some(corner) => corners.push(corner),
            None => rest.push((pick.0, pick.1)),
        }
    }
    if corners.is_empty() {
        return None;
    }
    // (a fillet's one pick where another part touches it is that joint's, not the corner's)
    let touched = |at: P3| parts.iter().enumerate().any(|(k, (_, other))| k != part && distance_within(other, at, TOUCH) <= TOUCH);
    if s.weld_type == "fillet" && picks.len() == 1 && picks[0].2.at.is_some_and(touched) {
        return None;
    }
    Some(Named { part, edges, arms, corners, rest })
}

/// The one corner that is all the picks name, for its fill's texture ([`super::relief_run`]): the
/// crease between its two bends' skins from the base up to where the walls start, a way out of the
/// corner, and half the width between the two bends' ends there.
pub(super) fn run(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<(Vec<P3>, P3, f64)> {
    let named = named(s, parts)?;
    let [corner] = &named.corners[..] else { return None };
    // (three creases run out of a corner without a seam)
    if corner.closed || !named.rest.is_empty() {
        return None;
    }
    run_of(parts[named.part].1, &named.edges, corner.bends.map(|k| &named.arms[k]))
}

/// [`run`] of the first corner the picks name, whatever else they name, for the arrow of the face's height: where three
/// bends meet a short way through the middle of the ball between them.
pub(super) fn first_run(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<(Vec<P3>, P3, f64)> {
    let named = named(s, parts)?;
    let (corner, body) = (named.corners.first()?, parts[named.part].1);
    if !corner.closed {
        return run_of(body, &named.edges, corner.bends.map(|k| &named.arms[k]));
    }
    let [p, q] = corner.bends.map(|k| &named.arms[k]);
    let g = closed::third(body, &named.edges, [p, q])?;
    let (middle, way) = closed::ball_middle(body, &named.edges, [p, q, &g])?;
    let along = vunit(cross(way, p.w))?;
    Some((vec![vsub(middle, along), middle, vadd(middle, along)], way, 1.0))
}

/// [`run`] of the corner between the bends `pair`, which no third one meets.
fn run_of(body: &Body, edges: &Edges, pair: [&Arm; 2]) -> Option<(Vec<P3>, P3, f64)> {
    let (bends, turned, _) = carried(body, edges, pair)?;
    // (the skin that stands out at the corner: the bends' outside, or inside where the sheets turn away)
    let (skin, out) = if turned == Turned::In { (1, 1.0) } else { (0, -1.0) };
    // (two bends sharp there meet in a point, and no crease runs down between them)
    if bends.iter().any(|c| c.arm.radii[skin] < SAME) {
        return None;
    }
    let [p, q] = [&bends[0], &bends[1]].map(|c| BendSkin {
        origin: c.arm.origin,
        axis: c.arm.w,
        along: c.along,
        down: c.down,
        radius: c.arm.radii[skin],
        turn: c.turn,
    });
    let path = crease(&p, &q, 16)?;
    // each bend's end, where its wall starts
    let [a, b] = [(&bends[0], p), (&bends[1], q)].map(|(c, skin)| {
        let end = c.arm.end.iter().map(|&e| dot(vsub(e, c.arm.origin), c.arm.w)).fold(f64::INFINITY, f64::min);
        skin.at(end, c.turn)
    });
    let apart = vsub(a, b);
    let way = vscale(vsub(vscale(p.down, std::f64::consts::SQRT_2), vadd(p.along, q.along)), out);
    Some((path, way, dot(apart, apart).sqrt() / 2.0))
}

/// The corner picked by its two bends' ends, filled by itself ([`corner_fill`]). `None` where the picks name no such
/// corner, or each one they name ([`named`]) has an open seam over it and is laid with that seam's face ([`seam::run_on`]).
pub(super) fn by_itself(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<BuiltWeld> {
    let under_a_seam =
        |on: &Named| on.corners.iter().all(|corner| seam::is_under_one(s, parts[on.part].1, &on.edges, corner.bends.map(|k| &on.arms[k])));
    if named(s, parts).as_ref().is_some_and(under_a_seam) {
        return None;
    }
    corner_fill(s, parts, &clicks(s, parts, |_| true))
}

/// Tells in `notices`, those of the weld `s`, that it has no end of its own to taper or round, where nothing but corners is picked and one of
/// them no third bend closes: the weld is the one with square ends (AlexanderMech, 30 Dec 2026).
pub(super) fn no_ends_told(s: &WeldSettings, parts: &[(&str, &Body)], notices: &mut Vec<WeldNotice>) {
    // (the ends first: the corners are read off every bend of the part)
    if seam::shaped(s) && named(s, parts).is_some_and(|on| on.rest.is_empty() && on.corners.iter().any(|corner| !corner.closed)) {
        seam::no_end_told(s, notices);
    }
}

/// Told where [`unlike_sheets`].
pub(super) const UNLIKE_SHEETS: &str =
    "the two bends picked are of sheets of unlike thickness, and the corner between them can't be filled: weld its seams one by one";

/// Whether the ends of two bends of one part are picked, their axes square and crossing, their sheets not as thick: the corner
/// between them is not filled ([`base_of`]), and a fillet would lie as a block across it.
pub(super) fn unlike_sheets(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    let two = ["line", "groove"].into_iter().find_map(|g| picked(s, g, parts).ok().filter(|l| l.len() == 2)).unwrap_or_default();
    let [Picked { edge: false, part, index: a, .. }, Picked { edge: false, part: other, index: b, .. }] = two[..] else { return false };
    if part != other {
        return false;
    }
    let body = parts[part].1;
    let edges = body.edge_faces_and_points();
    // the bend's axis at the face it ends on, and how thick its sheet is
    let end = |f: usize| {
        let round = edges.iter().filter(|(fs, _)| fs.iter().any(|&g| g as usize == f)).flat_map(|(fs, _)| fs);
        let skins: Vec<(P3, P3, f64)> = round
            .filter_map(|&g| match face_surface(body, g as usize) {
                Some(FaceSurface::Cylinder { origin, axis, radius }) => Some((arr(origin), arr(axis.vec()), radius)),
                _ => None,
            })
            .collect();
        let &(origin, axis, r) = skins.first()?;
        let about = |p: P3| away(p, origin, axis);
        let mut thick = skins.iter().filter(|skin| dot(about(skin.0), about(skin.0)) < SAME * SAME).map(|skin| (skin.2 - r).abs());
        Some((origin, axis, thick.find(|thick| *thick > SAME)?))
    };
    let (Some(p), Some(q)) = (end(a), end(b)) else { return false };
    let crossing = dot(p.1, q.1).abs() < ALIKE && dot(vsub(p.0, q.0), cross(p.1, q.1)).abs() < TOUCH;
    crossing && (p.2 - q.2).abs() > SAME
}

/// The corners the picks name ([`named`]), each filled whole; what else is picked on the part (its walls'
/// ends: the seam down to the corner) built as a weld of its own and, where it meets a corner's fill, in
/// one body with it. `None` where the picks name no corner, or one is not filled.
pub(super) fn picked_corners(s: &WeldSettings, parts: &[(&str, &Body)], task: Option<&WeldTask>, curved: bool) -> Option<Result<BuiltWeld>> {
    let Some(Named { part, edges, arms, corners, rest }) = named(s, parts) else { return round::picked(s, parts) };
    let name = parts[part].0;
    let with = |line: Vec<(&str, WeldPick)>| {
        let mut one = s.clone();
        for k in GROUPS {
            one.picks.remove(k);
        }
        for (k, pick) in line {
            one.picks.entry(k.to_owned()).or_default().push(pick);
        }
        // (the sides are counted by the picks' places: each of these keeps its own)
        one.corner_sides = some_word(counted(&one).map(|(group, pick)| word_for(s, group, pick).unwrap_or_default()).collect());
        one
    };
    let mut built = BuiltWeld { bodies: Vec::new(), notices: Vec::new() };
    let mut rest = rest;
    let tell = |notices: &mut Vec<WeldNotice>, told: Vec<WeldNotice>| {
        for n in told {
            if !notices.contains(&n) {
                notices.push(n);
            }
        }
    };
    for corner_picked in &corners {
        let [p, q] = corner_picked.bends.map(|k| &arms[k]);
        let on = |a: &Arm| WeldPick {
            point: None,
            edge: None,
            face: a.end.first().copied(),
            body: Some(name.to_owned()),
            index: Some(a.face),
            name: None,
            from_edges: None,
            source: None,
        };
        let mut one = with(vec![("line", on(p)), ("line", on(q))]);
        one.corner_sides = for_corner(s, &picks_on(s, parts, &edges, &arms, corner_picked)).corner_sides;
        // (one face can be the end of both: a round cutout's wall)
        let clicks = clicks_on(s, parts, &edges, &arms, corner_picked);
        let filled = |own: &WeldSettings, at: &Place| {
            let (own, clicks) = (at.settings(own), at.clicks(&clicks));
            if p.face == q.face { corner_in_layers(&own, at.parts, part, at.edges, at.arms, &clicks) } else { corner_fill(&own, at.parts, &clicks) }
        };
        // (its walls' ends picked too, in any order: one weld runs on up the seam between them, W822)
        let flush = |at: &Place| filled(&WeldSettings { face: "flat".into(), blend_toes: false, ..one.clone() }, at);
        let fill = match seam::run_on(s, (parts, part), &edges, [p, q], &rest, flush, &mut built.notices) {
            Some((fill, left)) => {
                rest = left;
                fill
            }
            None => filled(&one, &Place { parts, edges: &edges, arms: [p, q], by: [0.0; 3] })?,
        };
        built.bodies.extend(fill.bodies);
        tell(&mut built.notices, fill.notices);
    }
    // (several corners, or another seam picked beside them, run along no one path)
    if corners.len() > 1 || !rest.is_empty() {
        built.notices.retain(|n| !matches!(n, WeldNotice::PathCourse { .. }));
    }
    if !rest.is_empty() {
        let mut own = with(rest.iter().map(|&(k, w)| (k, w.clone())).collect());
        let left = |pick: &WeldPick| rest.iter().any(|&(_, w)| std::ptr::eq(w, pick));
        let places = counted(s).enumerate().filter(|(_, (_, pick))| left(pick)).map(|(place, _)| place);
        own.corner_sides = places.map(|place| word_of(s, place).cloned().unwrap_or_default()).collect();
        // where the cutout goes up a wall, the seam over it runs down to the bends on the wall as it is filled
        let cut_up = relief::depth_asked(s).is_none() && corners.iter().any(|c| !c.walls.is_empty());
        let filled = |body: &Body| {
            let one = built.bodies.iter().try_fold(body.clone(), |all, fill| solidcraft_kernel::boolean(&all, fill, BoolOp::Union).ok().flatten())?;
            let mut asked = own.clone();
            for pick in asked.picks.values_mut().flatten() {
                pick.index = Some(beside::place_on(pick, body, &one)?);
                (pick.name, pick.from_edges) = (None, None);
            }
            Some((one, asked))
        };
        let filled = if cut_up { filled(parts[part].1) } else { None };
        let (one, own) = filled.map_or((None, own), |(one, asked)| (Some(one), asked));
        let on: Vec<(&str, &Body)> = parts.iter().enumerate().map(|(k, &(n, b))| (n, one.as_ref().filter(|_| k == part).unwrap_or(b))).collect();
        match build_with(&own, &on, task, curved) {
            Ok((got, _)) => {
                // (a seam shown in its passes stays apart from the corner: one body would lose them)
                let joins = got.bodies.len() == 1 || !wants_passes(s);
                for mut bead in got.bodies {
                    let mut apart = Vec::new();
                    for fill in std::mem::take(&mut built.bodies) {
                        match solidcraft_kernel::boolean(&fill, &bead, BoolOp::Union) {
                            Ok(Some(one)) if joins && one.lumps().is_ok_and(|l| l.len() == 1) => bead = one,
                            _ => apart.push(fill),
                        }
                    }
                    apart.push(bead);
                    built.bodies = apart;
                }
                tell(&mut built.notices, got.notices);
            }
            Err(WeldBuildRefusal::Picks(_)) => built.notices.push(WeldNotice::PicksSkipped { count: rest.len() }),
            Err(why) => return Some(Err(why)),
        }
    }
    Some(Ok(built))
}

/// The weld picked on the two faces that bends of one part end on at its corner: that corner filled
/// ([`corner`]), on the side of `clicks`. `None` for any other picks.
pub(super) fn corner_fill(s: &WeldSettings, parts: &[(&str, &Body)], clicks: &[P3]) -> Option<BuiltWeld> {
    at_ends(s, parts, |part, edges, bends| corner_in_layers(s, parts, part, edges, bends, clicks))
}

/// What `of` gives first for two bends that end on the two faces of one part picked, wherever on these the picks are.
fn at_ends<T>(s: &WeldSettings, parts: &[(&str, &Body)], of: impl Fn(usize, &Edges, [&Arm; 2]) -> Option<T>) -> Option<T> {
    let line = ["line", "groove"].into_iter().find_map(|g| picked(s, g, parts).ok().filter(|l| l.len() == 2))?;
    let [Picked { edge: false, part, index: a, .. }, Picked { edge: false, part: other, index: b, .. }] = line[..] else { return None };
    if part != other || a == b {
        return None;
    }
    let body = parts[part].1;
    let edges = body.edge_faces_and_points();
    if !near_round(body, &edges, &[a, b]) {
        return None;
    }
    let arms = all_arms(body, &edges);
    let [p, q] = [a, b].map(|f| arms.iter().filter(|arm| arm.faces.contains(&f)).collect::<Vec<_>>());
    p.iter().flat_map(|p| q.iter().map(move |q| [*p, *q])).find_map(|bends| of(part, &edges, bends))
}
