//! All around a bent sheet that lies with a flange or its web on another part (#24180, B3-2, B8-3, B8-4,
//! B32-5, B32-7, B34-7): along each side of the flat a bead on the upright edge, and under each bend a
//! bead in its curve (its heel). The kernel's bead wraps the corners of the upright sides but has no
//! corner where a bend starts, so the bead ended square there and the heel stayed bare or loose. Here
//! the bead turns round the bend's end, from the one run's section to the other's, whatever their sizes
//! (runs that meet go over smoothly, AlexanderMech 24 Dec): one body.

use cad_geom::bend_end::{BendEnd, CornerSection, EndSection};
use cad_geom::det::DetMath;
use solidcraft_kernel::api::{Loop2, Plane, Region2, Vec2};
use solidcraft_kernel::{Body, FaceSurface, face_surface, loft_regions, union_all};

use super::{
    BuiltWeld, FilletPick, TOUCH, WeldBuildRefusal, WeldNotice, arr, bar_contact, cross, distance_within, dot, end_shapes, face_at, fillet_joints,
    fillet_leg, fillet_side, in_order_of, joint_faces, on_face, open_foot, picked, side_joint, sized, standing_first, unread_picks, vadd, vscale,
    vsub, vunit,
};
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_tolerance::Level;

type P3 = [f64; 3];

/// A bend that starts flat on the floor along a foot's edge.
struct Heel {
    /// Its joint: a point on the bend, a point on the floor.
    joint: FilletPick,
    /// The way off the foot along the floor, under the bend; the bend's outside radius, and its inside one.
    away: P3,
    radius: f64,
    inside: f64,
}

/// What lies along one edge of the foot.
enum Side {
    /// A joint with the floor, and the way out from it along the floor.
    Corner(FilletPick, P3),
    Heel(Heel),
    /// An edge of the cutout between two bends that turn a corner: the bead round the bends spans it.
    Relief,
    /// No corner there: flush with the floor's edge, or past it.
    Bare,
}

/// A foot with a heel: its sides in order round it, each from its start to its end.
struct Foot {
    part: usize,
    m: P3,
    sides: Vec<([P3; 2], Side)>,
}

fn near(a: P3, b: P3) -> bool {
    dot(vsub(a, b), vsub(a, b)) < 1e-6
}

fn middle([a, b]: [P3; 2]) -> P3 {
    vscale(vadd(a, b), 0.5)
}

/// The heel along the foot's edge `ends` of part `part`, whose side face is `g`. `None` for any other
/// face, and for a round that is no sheet's bend (a block's rounded edge: no round inside it).
fn heel(parts: &[(&str, &Body)], part: usize, g: usize, ends: [P3; 2], m: P3) -> Option<Heel> {
    let body = parts[part].1;
    let Some(FaceSurface::Cylinder { origin, axis, radius }) = face_surface(body, g) else { return None };
    let (o, axis) = (arr(origin), arr(axis.vec()));
    let mid = middle(ends);
    // (flat on the floor where it starts, its axis above it)
    let (_, n) = on_face(body, g, mid, TOUCH)?;
    if dot(n, m) > -0.999 || dot(vsub(o, mid), m) <= 0.0 {
        return None;
    }
    let inside = (0..body.face_count()).find_map(|f| match face_surface(body, f) {
        Some(FaceSurface::Cylinder { origin, axis: other, radius: inside }) => {
            let off = vsub(arr(origin), o);
            let off = vsub(off, vscale(axis, dot(off, axis)));
            (inside < radius && dot(arr(other.vec()), axis).abs() > 1.0 - 1e-9 && dot(off, off) < 1e-6).then_some(inside)
        }
        _ => None,
    })?;
    let centre = vadd(mid, vscale(m, radius));
    let across = vunit(cross(vsub(ends[1], ends[0]), m))?;
    // (a sixth of a quarter turn up the bend: on every bend a sheet has)
    let (over, up) = 15.0_f64.to_radians().det_sin_cos();
    [1.0, -1.0].into_iter().find_map(|way| {
        let away = vscale(across, way);
        let on_bend = vadd(centre, vscale(vsub(vscale(away, over), vscale(m, up)), radius));
        let (on_bend, _) = on_face(body, g, on_bend, 1e-3)?;
        let floor = vadd(mid, vscale(away, radius));
        face_at(parts, floor).filter(|(other, ..)| *other != part)?;
        Some(Heel { joint: FilletPick::Faces([on_bend, floor]), away, radius, inside })
    })
}

/// The joint of the foot's edge `ends` of part `part` whose side face is `g`, over a hole in the floor at its
/// middle: beside the hole, where the bead stops and starts again. `None` where the edge lies on more than one
/// floor, whose joints are not one side's.
fn beside_hole(parts: &[(&str, &Body)], part: usize, g: usize, ends: [P3; 2], m: P3) -> Option<FilletPick> {
    let at = |&t: &f64| side_joint(parts, part, g, vadd(ends[0], vscale(vsub(ends[1], ends[0]), t)), m);
    let floor = |joint: &FilletPick| joint_faces(joint, parts).map(|(_, [_, (other, face, _)])| (other, face));
    let mut found = open_foot::PLACES.iter().filter_map(at);
    let first = found.next()?;
    let one = floor(&first)?;
    found.all(|joint| floor(&joint) == Some(one)).then_some(first)
}

/// Whether one of `joints` is at the foot of a bent sheet that lies on a bend, which all around goes round.
pub(super) fn lies_on_one(joints: &[FilletPick], parts: &[(&str, &Body)]) -> bool {
    joints.iter().any(|joint| foot(joint, parts).is_some())
}

/// The foot of the joint `pick`, where a heel lies along one of its edges. `None` for any other joint, a
/// foot whose edges do not close, and one with an opening through it.
fn foot(pick: &FilletPick, parts: &[(&str, &Body)]) -> Option<Foot> {
    let (pair, on) = joint_faces(pick, parts)?;
    standing_first(pair, on, parts).into_iter().find_map(|wall| {
        let ((part, side, _), (floor, m)) = (on[wall], (pair[1 - wall], on[1 - wall].2));
        let body = parts[part].1;
        let edges = open_foot::level_edges(body, m, floor);
        let start = edges.iter().position(|e| e.1 == side)?;
        let mut walk = vec![(start, edges[start].2)];
        while let Some(&(_, [_, end])) = walk.last()
            && !near(end, walk[0].1[0])
        {
            let next = (0..edges.len()).find_map(|j| {
                let (id, _, [a, b], ..) = edges[j];
                if id != edges[start].0 || walk.iter().any(|w| w.0 == j) {
                    return None;
                }
                if near(a, end) { Some((j, [a, b])) } else { near(b, end).then_some((j, [b, a])) }
            })?;
            walk.push(next);
        }
        let lines: Vec<(usize, [P3; 2])> = edges.iter().map(|e| (e.1, e.2)).collect();
        if walk.iter().any(|w| open_foot::crosses(body, &lines, w.0)) {
            return None;
        }
        let sides = walk.iter().map(|&(k, ends)| {
            let (_, g, _, mid, _) = &edges[k];
            let joint = side_joint(parts, part, *g, *mid, m).or_else(|| beside_hole(parts, part, *g, ends, m));
            let corner = joint.and_then(|joint| {
                let (_, n) = on_face(body, *g, *mid, TOUCH)?;
                Some(Side::Corner(joint, vunit(vsub(n, vscale(m, dot(n, m))))?))
            });
            (ends, corner.or_else(|| heel(parts, part, *g, ends, m).map(Side::Heel)).unwrap_or(Side::Bare))
        });
        let mut foot = Foot { part, m, sides: sides.collect() };
        foot.sides.iter().any(|(_, side)| matches!(side, Side::Heel(_))).then(|| {
            foot.mark_reliefs();
            foot
        })
    })
}

impl Foot {
    /// The sides from one heel to the next that stay within the corner the two bends' lines meet in:
    /// the cutout there, not the sheet's own edges.
    fn mark_reliefs(&mut self) {
        let count = self.sides.len();
        let heels: Vec<usize> = (0..count).filter(|&i| matches!(self.sides[i].1, Side::Heel(_))).collect();
        let mut cut = Vec::new();
        for (k, &i) in heels.iter().enumerate() {
            let j = heels[(k + 1) % heels.len()];
            let (a, b) = (self.sides[i].0, self.sides[j].0);
            let (u, v) = (vsub(a[1], a[0]), vsub(b[1], b[0]));
            let turn = dot(cross(u, v), self.m);
            if turn * turn <= 1e-12 * dot(u, u) * dot(v, v) {
                continue;
            }
            let meet = vadd(a[1], vscale(u, dot(cross(vsub(b[0], a[1]), v), self.m) / turn));
            let off = |p: P3| dot(vsub(p, meet), vsub(p, meet));
            let within = off(middle(a)).min(off(middle(b)));
            let between: Vec<usize> = (1..count).map(|n| (i + n) % count).take_while(|&n| n != j).collect();
            if between.iter().all(|&n| self.sides[n].0.iter().all(|&p| off(p) < within)) {
                cut.extend(between);
            }
        }
        for n in cut {
            self.sides[n].1 = Side::Relief;
        }
    }

    /// Whether `other` is this foot, read from another of its joints.
    fn is(&self, other: &Foot) -> bool {
        self.part == other.part && other.sides.first().is_some_and(|o| self.sides.iter().any(|s| near(middle(s.0), middle(o.0))))
    }

    /// Leaves the sides bare that `picks` do not name, and gives which of `picks` name one with a bead.
    fn keep(&mut self, picks: &[FilletPick], parts: &[(&str, &Body)]) -> Vec<usize> {
        let key = |pick: &FilletPick| {
            joint_faces(pick, parts).map(|(_, on)| {
                let mut key = on.map(|(part, face, _)| (part, face));
                key.sort_unstable();
                key
            })
        };
        let named: Vec<Option<[(usize, usize); 2]>> = picks.iter().map(&key).collect();
        let mut found = Vec::new();
        for (_, side) in &mut self.sides {
            let joint = match side {
                Side::Corner(joint, _) => *joint,
                Side::Heel(heel) => heel.joint,
                Side::Relief | Side::Bare => continue,
            };
            let its = key(&joint);
            let before = found.len();
            found.extend((0..named.len()).filter(|&i| its.is_some() && named[i] == its));
            if found.len() == before {
                *side = Side::Bare;
            }
        }
        found
    }

    /// Whether a side with a bead meets a heel with one.
    fn turns(&self) -> bool {
        let count = self.sides.len();
        (0..count).any(|i| {
            matches!(self.sides[i].1, Side::Heel(_))
                && [i + 1, i + count - 1].into_iter().any(|j| matches!(self.sides[j % count].1, Side::Corner(..)))
        })
    }

    /// The upright sides that meet end to end, each row of them in order.
    fn rows(&self) -> Vec<Vec<FilletPick>> {
        let count = self.sides.len();
        let first = self.sides.iter().position(|(_, side)| matches!(side, Side::Heel(_))).unwrap_or(0);
        let mut rows = vec![Vec::new()];
        for i in (0..count).map(|n| (first + n) % count) {
            if let Side::Corner(joint, _) = &self.sides[i].1
                && let Some(row) = rows.last_mut()
            {
                row.push(*joint);
            } else {
                rows.push(Vec::new());
            }
        }
        rows.retain(|row| !row.is_empty());
        rows
    }
}

/// Fillet `s` all around the feet it names, each with a heel, or along the sides and bends of them picked one by
/// one (B32-7). `None` for any other weld, and where a bead of it does not build (a bead a side then, as for any
/// foot that is not closed). `Err`: what to tell beside those where only a corner of sides picked one by one is open.
/// shortcut: whole beads with plain toes on the arrow side; upgrade when lengths or blended toes are
/// asked for round a bend's heel.
pub(super) fn around(s: &WeldSettings, parts: &[(&str, &Body)], level: Level) -> Option<std::result::Result<BuiltWeld, WeldNotice>> {
    if s.side == "other" || s.blend_toes || s.spans.is_some() || s.extent.is_some() || s.stretch.is_some() {
        return None;
    }
    let picks = fillet_joints(&picked(s, "line", parts).ok()?, parts).0;
    if !s.all_around {
        // (asked of every fillet: its feet are read only where a bend is among several joints)
        let on_bend = |pick: &FilletPick| joint_faces(pick, parts).is_some_and(|(pair, on)| bar_contact(pair, on, parts).is_some());
        let square = end_shapes(s) == [solidcraft_kernel::bead::End::Square; 2];
        if s.both_sides || !square || picks.len() < 2 || !picks.iter().any(on_bend) || unread_picks(s, parts) > 0 {
            return None;
        }
    }
    let mut feet: Vec<Foot> = Vec::new();
    for pick in &picks {
        let found = foot(pick, parts)?;
        if !feet.iter().any(|f| f.is(&found)) {
            feet.push(found);
        }
    }
    if !s.all_around {
        // (a pick with no side here, on a second plate or over an opening: a bead a pick then, none left out)
        let found: Vec<usize> = feet.iter_mut().flat_map(|foot| foot.keep(&picks, parts)).collect();
        if !(0..picks.len()).all(|i| found.contains(&i)) || !feet.iter().all(Foot::turns) {
            return None;
        }
    }
    let first = picks.first()?;
    let _span = solidcraft_profile::span("weld", "fillet_round_heels");
    let arrow = WeldSettings { all_around: true, both_sides: false, side: "arrow".to_owned(), ..s.clone() };
    let mut built = BuiltWeld { bodies: Vec::new(), notices: Vec::new() };
    let (mut open, mut bare) = (0, 0);
    let leg = fillet_leg(s)?;
    // (the share of the size asked that each row and each side alone is laid at)
    let mut shares: Vec<f64> = Vec::new();
    // (the picks of a joint of each run, with its own share)
    let mut runs: Vec<(Vec<WeldPick>, f64)> = Vec::new();
    for foot in &feet {
        let mut bodies = Vec::new();
        // the corners between upright sides are the kernel's; a side alone, and the heels, are prisms
        let mut apart: Vec<FilletPick> = Vec::new();
        for mut row in foot.rows() {
            row.iter_mut().for_each(|joint| in_order_of(first, joint, parts));
            if row.len() == 1 {
                apart.append(&mut row);
                continue;
            }
            // (the kernel refuses such a row on some sheets, an angle's three sides: the foot's own bead then)
            let got = wrapped(&arrow, parts, level, &row).or_else(|| super::foot::upright(&arrow, parts, &row, level))?;
            shares.push(sized::share_told(&got.notices));
            runs.extend(row.first().and_then(|joint| run_of(joint, sized::share_told(&got.notices), parts)));
            bodies.extend(got.bodies);
            built.notices.extend(got.notices);
        }
        apart.extend(foot.sides.iter().filter_map(|(_, side)| match side {
            Side::Heel(heel) => Some(heel.joint),
            _ => None,
        }));
        apart.iter_mut().for_each(|joint| in_order_of(first, joint, parts));
        let mut each = WeldSettings { all_around: false, ends: "square".into(), last_end: None, ..arrow.clone() };
        each.picks.insert("line".to_owned(), face_picks(&apart, parts)?);
        let (got, _) = fillet_side(&each, parts, level, false, None, 0.0, false).ok()?;
        if got.notices.iter().any(|n| matches!(n, WeldNotice::PicksSkipped { .. })) {
            return None;
        }
        shares.push(sized::share_told(&got.notices));
        // (the joints laid alone, where they are of several sizes; else all at the one)
        match got.notices.iter().find_map(|n| if let WeldNotice::RunSizes { runs } = n { Some(runs) } else { None }) {
            Some(own) => runs.extend(own.iter().cloned()),
            None => runs.extend(apart.iter().filter_map(|joint| run_of(joint, sized::share_told(&got.notices), parts))),
        }
        bodies.extend(got.bodies);
        built.notices.extend(got.notices);
        // (a side's end is looked for inside the smallest bead: at the leg asked, that place may lie past a sheet's edge)
        let (bodies, left) = joined(foot, bodies, shares.iter().copied().fold(1.0, f64::min) * leg);
        built.bodies.extend(bodies);
        open += left;
        bare += foot.sides.iter().filter(|(_, side)| matches!(side, Side::Bare)).count();
    }
    if let Some(told) = sized::on_some(shares, leg)
        && !built.notices.contains(&told)
    {
        built.notices.push(told);
    }
    built.notices.retain(|n| !matches!(n, WeldNotice::RunSizes { .. }));
    if sized::on_some(runs.iter().map(|(_, share)| *share), leg).is_some() {
        built.notices.push(WeldNotice::RunSizes { runs });
    }
    // (one length for the whole weld; a course is one bead's, and they are joined)
    let length: f64 = built.notices.iter().filter_map(|n| if let WeldNotice::PathLength { length } = n { Some(*length) } else { None }).sum();
    built.notices.retain(|n| !matches!(n, WeldNotice::PathLength { .. } | WeldNotice::PathCourse { .. }));
    if length > 0.0 {
        built.notices.push(WeldNotice::PathLength { length });
    }
    if open > 0 && !s.all_around {
        return Some(Err(WeldNotice::Curved(super::CORNER_OPEN.to_owned())));
    }
    if open > 0 {
        built.notices.push(WeldNotice::AroundNotBuilt { why: format!("{open} corner(s) beside a bend stay open") });
    }
    if bare > 0 && s.all_around {
        built.notices.push(WeldNotice::AroundSidesFlush { sides: bare });
    }
    if s.both_sides {
        built.notices.push(WeldNotice::OtherSideNotBuilt { why: super::NO_INSIDE.to_owned() });
    }
    Some(Ok(built))
}

/// A run as [`WeldNotice::RunSizes`] names it: the picks of its `joint`, and the `share` of the size asked it has.
pub(super) fn run_of(joint: &FilletPick, share: f64, parts: &[(&str, &Body)]) -> Option<(Vec<WeldPick>, f64)> {
    Some((face_picks(std::slice::from_ref(joint), parts)?, share))
}

/// The faces of each of `joints`, as picks.
pub(super) fn face_picks(joints: &[FilletPick], parts: &[(&str, &Body)]) -> Option<Vec<WeldPick>> {
    let mut picks = Vec::new();
    for joint in joints {
        let (at, on) = joint_faces(joint, parts)?;
        picks.extend(at.into_iter().zip(on).map(|(at, (part, index, _))| WeldPick {
            point: None,
            edge: None,
            face: Some(at),
            body: Some(parts[part].0.to_owned()),
            index: Some(index),
            name: None,
            from_edges: None,
            source: None,
        }));
    }
    Some(picks)
}

/// One bead along the sides `row` of a foot, its corners wrapped, at the size that fits where the one
/// asked does not (F7). `None` where it does not build or leaves a side out.
fn wrapped(s: &WeldSettings, parts: &[(&str, &Body)], level: Level, row: &[FilletPick]) -> Option<BuiltWeld> {
    let bead = |s: &WeldSettings| fillet_side(s, parts, level, false, Some(row.to_vec()), 0.0, false).map(|(built, _)| built);
    let built = match bead(s) {
        Err(WeldBuildRefusal::TooLarge { asked, fits, .. }) if fits > 0.0 && fits < asked => {
            let mut built = bead(&super::with_size_share(s, fits / asked)).ok()?;
            built.notices.push(WeldNotice::SizeReduced { share: fits / asked });
            built
        }
        built => built.ok()?,
    };
    let unread = unread_picks(s, parts);
    let left_out = built.notices.iter().any(|n| matches!(n, WeldNotice::PicksSkipped { count } if *count > unread));
    (!left_out).then_some(built)
}

/// `bodies`, the beads laid along `foot`'s sides, those that meet at the end of a heel joined into one,
/// and how many such corners stay open.
fn joined(foot: &Foot, bodies: Vec<Body>, leg: f64) -> (Vec<Body>, usize) {
    let count = foot.sides.len();
    // which body each goes into, and the corners of each
    let mut into: Vec<usize> = (0..bodies.len()).collect();
    let mut corners: Vec<(usize, Body)> = Vec::new();
    let mut open = 0;
    for (i, (ends, side)) in foot.sides.iter().enumerate() {
        let Side::Heel(heel) = side else { continue };
        let along = vunit(vsub(ends[1], ends[0]));
        let under = vadd(middle(*ends), vscale(heel.away, heel.radius));
        let of_heel = (0..bodies.len()).find(|&b| distance_within(&bodies[b], under, TOUCH) <= TOUCH);
        for (e, j) in [(0, (i + count - 1) % count), (1, (i + 1) % count)] {
            let Side::Corner(_, out) = &foot.sides[j].1 else { continue };
            let at = End { p: ends[e], out: *out, away: heel.away, m: foot.m, leg };
            let of_side = (0..bodies.len()).find(|&b| at.face_of(&bodies[b]).is_some());
            let (Some(b), Some(h), Some(along)) = (of_side, of_heel, along) else {
                open += 1;
                continue;
            };
            // a side in line with the heel meets it end to end; one square to it turns round to it
            if dot(*out, heel.away) <= 0.999 {
                let turned = if dot(*out, along).abs() > 0.999 { at.corner(&bodies[b], &bodies[h], heel) } else { None };
                let Some(turned) = turned else {
                    open += 1;
                    continue;
                };
                corners.push((h, turned));
            }
            let (from, to) = (into[b], into[h]);
            into.iter_mut().filter(|x| **x == from).for_each(|x| *x = to);
        }
    }
    let mut out = Vec::new();
    for group in 0..bodies.len() {
        let own: Vec<&Body> = bodies.iter().zip(&into).filter(|(_, x)| **x == group).map(|(body, _)| body).collect();
        if own.len() < 2 && !corners.iter().any(|(h, _)| into[*h] == group) {
            out.extend(own.into_iter().cloned());
            continue;
        }
        let pieces = corners.iter().filter(|(h, _)| into[*h] == group).map(|(_, piece)| piece);
        let all: Vec<&Body> = own.iter().copied().chain(pieces).collect();
        match union_all(&all) {
            Ok(one) => out.push(one),
            Err(_) => {
                open += own.len() - 1;
                out.extend(own.into_iter().cloned());
            }
        }
    }
    (out, open)
}

/// The end of an upright side at `p`, where a heel starts: the way out from the side and the way off
/// the foot under the bend, both along the floor of normal `m`.
struct End {
    p: P3,
    out: P3,
    away: P3,
    m: P3,
    leg: f64,
}

/// How many steps a corner is turned in: 7.5° each, which a cubic loft follows a quarter turn of a few mm through
/// to well under a hundredth.
const TURN_STEPS: u32 = 12;

/// The flat face of `bead` at `q`, looking along `way`: its square end.
fn square_end(bead: &Body, q: P3, way: P3) -> Option<usize> {
    let face = bead.face_within(q.into(), 1e-3).ok().flatten()?;
    let n = bead.face_plane_normal(face).ok().flatten()?.value;
    (dot(n, way) > 0.999).then_some(face)
}

impl End {
    /// A point inside a bead's square end here.
    fn inside(&self) -> P3 {
        vadd(self.p, vscale(vadd(self.out, self.m), 0.1 * self.leg))
    }

    /// The square end `bead` has here.
    fn face_of(&self, bead: &Body) -> Option<usize> {
        square_end(bead, self.inside(), self.away)
    }

    /// The section `bead` ends in at its flat `face` here: its toes, along `way` and up, and how far its face bows,
    /// read a hair `into` the bead.
    fn section(&self, bead: &Body, face: usize, way: P3, into: P3) -> Option<EndSection> {
        let edges = bead.edge_faces_and_points();
        let own = edges.iter().filter(|(faces, _)| faces.contains(&(face as u32)));
        let corners = own.flat_map(|(_, points)| points.first().into_iter().chain(points.last()));
        let places: Vec<Vec2> = corners.map(|&q| vsub(arr(q), self.p)).map(|q| Vec2::new(dot(q, way), dot(q, self.m))).collect();
        let toe = places.iter().copied().filter(|q| q.y.abs() <= TOUCH).max_by(|a, b| a.x.total_cmp(&b.x))?;
        let top = places.iter().copied().max_by(|a, b| a.y.total_cmp(&b.y))?;
        let flat = EndSection { toe, top, bow: 0.0 };
        let (over, back, wide) = flat.over()?;
        let turned = |v: Vec2| vadd(vscale(way, v.x), vscale(self.m, v.y));
        let from = vadd(vadd(self.p, turned(over)), vscale(into, TOUCH));
        let hits = bead.face_hits_by_ray(from, turned(back)).ok()?;
        let first = hits.iter().map(|hit| hit.distance).filter(|d| *d > 1e-6).min_by(f64::total_cmp)?;
        Some(EndSection { bow: wide - first, ..flat })
    }

    /// The corner between the side's bead and the heel's, outside the sheet's end: the side's section turned round
    /// the bend's end into the heel's ([`BendEnd`]), up the sheet's end face as far as the two reach. `None` where a
    /// bead has no square end here, and where the kernel does not loft it.
    fn corner(&self, bead: &Body, heel_bead: &Body, heel: &Heel) -> Option<Body> {
        let under = vadd(vadd(self.p, vscale(heel.away, heel.radius)), vscale(self.m, 0.1 * self.leg));
        let ends = [self.face_of(bead)?, square_end(heel_bead, under, self.out)?];
        let flat = self.section(bead, ends[0], self.out, vscale(self.away, -1.0))?;
        // (up a side that leans the corner is another)
        if flat.top.x.abs() > TOUCH {
            return None;
        }
        let round = self.section(heel_bead, ends[1], self.away, vscale(self.out, -1.0))?;
        let turn = BendEnd { radii: [heel.radius, heel.inside], flat, round };
        lofted(|t| turn.at(t), self.p, [self.out, self.away, self.m])
    }
}

/// The corner at `p` lofted through the sections `at` gives of it, 0 to 1 of the way round: its ways out, along the
/// floor and up. `None` where the kernel does not loft it.
pub(super) fn lofted(at: impl Fn(f64) -> Option<CornerSection>, p: P3, [out, along, up]: [P3; 3]) -> Option<Body> {
    let sections: Option<Vec<(Plane, Region2)>> = (0..=TURN_STEPS)
        .map(|k| {
            let at = at(f64::from(k) / f64::from(TURN_STEPS))?;
            let x = vadd(vscale(out, at.way.x), vscale(along, at.way.y));
            let origin = vadd(p, vscale(along, at.back));
            Some((Plane { origin: origin.into(), x: x.into(), y: up.into() }, Region2 { outer: Loop2 { segs: at.outline }, holes: Vec::new() }))
        })
        .collect();
    loft_regions(&sections?).ok()
}
