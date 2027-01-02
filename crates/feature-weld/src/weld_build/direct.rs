//! Lengths of a straight fillet between two flat faces (From/To, intermittent) made as the whole one
//! is, as prisms ([`super::quick_fillet`]), for [`crate::weld_fillet`], which lays the lengths and
//! tells their notices whichever way they are made (W202).

use cad_geom::det::DetMath;
use cad_geom::track::{self, Track};
use solidcraft_geom::PlaneGeom;
use solidcraft_kernel::api::{Plane, Region2, Vec2, Vec3};
use solidcraft_kernel::bead::End;
use solidcraft_kernel::{Body, EdgeCurveKind, FaceSurface, PointClass, face_surface, levels_along_direction, revolve, transform};

use super::{MARK_HEIGHT, Ring, StraightCorner, TOUCH, arr, corner_with_openings, cross, dot, joint_faces, ring_foot, vadd, vscale, vsub, vunit};
use crate::weld::WeldSettings;
use crate::weld_fillet::{
    FilletFace, FilletNotice, FilletPick, FilletSize, FilletWeld, FootJoint, OutsideCorner, OutsideCorners, foot_told, openings,
};
use crate::weld_joints::DEFAULT_REACH_MM;
use crate::weld_tolerance::{Deviation, Level};

/// The rounding (mm) two numbers read off the parts for one place may differ by.
const HAIR: f64 = 1e-4;

/// The share of the kernel's own bound on a face's height a prism is made up to: past it the kernel
/// decides, and names the height that fits.
pub(super) const BOUND_SHARE: f64 = 0.99;

/// How far off a joint a part is asked whether it lies beside it (mm): past [`TOUCH`], or the edge of
/// an opening right on the joint still answers for the part.
pub(super) const BESIDE: f64 = 2.0 * TOUCH;
/// The shortest stretch of a joint a bead is laid on (mm), a straight corner's own least.
const LEAST: f64 = 0.1;
/// The share of its leg at which a toe is asked whether it lies on its part.
pub(crate) const TOE_ASKED: f64 = 0.98;
/// A plate's side that goes no more than this along the joint for each mm out is square to it.
const SQUARE_SIDE: f64 = 1e-3;
/// The cosine of the angle two faces meet at past which the edge between them is an opening's rim, not
/// a bend's: a slope that falls away more than `TOUCH` over the 2 `LEAST` it is asked at.
const RIM: f64 = 0.97;

/// The stretches of a straight joint between `ends` (along the unit `along` from `root`) that both
/// `bodies` lie beside, each across its own way in `ways` ([`stretches`]).
pub(super) fn straight_runs(bodies: [&Body; 2], root: [f64; 3], along: [f64; 3], ways: [[f64; 3]; 2], ends: [f64; 2]) -> Option<Vec<[f64; 2]>> {
    let [a, b] = ways.map(|way| Track::Straight { root, along, way, off: BESIDE });
    stretches([(bodies[0], a), (bodies[1], b)], Some(ends), LEAST)
}

/// How far off a joint between two parts the kernel asks whether an opening cuts it (mm): twice its fit
/// tolerance (its `joint_cut`), nearer than [`BESIDE`].
const ASKED_OFF: f64 = 0.02;

/// [`straight_runs`] as the kernel's proof of a bead sees the joint: every opening that would refuse it.
pub(crate) fn straight_runs_proved(
    bodies: [&Body; 2],
    root: [f64; 3],
    along: [f64; 3],
    ways: [[f64; 3]; 2],
    ends: [f64; 2],
) -> Option<Vec<[f64; 2]>> {
    let [a, b] = ways.map(|way| Track::Straight { root, along, way, off: ASKED_OFF });
    stretches_within([(bodies[0], a), (bodies[1], b)], Some(ends), ASKED_OFF, HAIR)
}

/// The arcs of `ring`, as angles from its `y`, that its flat part and its round one (`bodies`, in that
/// order) both lie beside; one from an angle to itself a turn on where nothing opens it. And the slits
/// ([`is_slit`]) the arcs run on over.
pub(super) fn ring_runs(bodies: [&Body; 2], ring: &Ring) -> Option<(Vec<[f64; 2]>, Vec<[f64; 2]>)> {
    ring_runs_off(bodies, ring, 0.0)
}

/// [`ring_runs`] of a round part whose foot stands `gap` off the flat one.
pub(super) fn ring_runs_off(bodies: [&Body; 2], ring: &Ring, gap: f64) -> Option<(Vec<[f64; 2]>, Vec<[f64; 2]>)> {
    let Ring { n, centre, radius, out, y, .. } = *ring;
    let flat = Track::OnFlat { centre, n, y, radius: radius + out * BESIDE };
    let wall = Track::OnWall { centre, n, y, radius, up: gap + BESIDE };
    let runs = stretches([(bodies[0], flat), (bodies[1], wall)], None, LEAST / radius)?;
    Some(bridged(runs, |open| bodies.iter().any(|body| is_slit(body, ring, open))))
}

/// The shares of a piece of a round wall between two edges that [`cut_flat`] asks at: a hole or a notch in the middle of a flat is none of
/// the flat's ends.
const ASKED_AT: [f64; 5] = [0.5, 0.125, 0.875, 0.25, 0.75];

/// Whether the foot of the round part `body` of `ring` leaves the circle somewhere and goes on there: between two edges up the wall no
/// face is within [`TOUCH`] of the circle, but the part's own metal is right behind the line from the one edge to the other. So it is along
/// a flat, where the wall stands back, and round a rib or a key that stands out. Behind that line a keyway, a notch and a slit are open; one
/// of them in the middle of a flat leaves the flat beside it ([`ASKED_AT`]). [`ring_runs`] does not tell a narrow flat: one 4 wide on a bar of
/// radius 15 stands back 0.13 and turns by 7.7 degrees at its edges, as a wall does that bends away. `None` where an edge cannot be read.
pub(super) fn cut_flat(body: &Body, ring: &Ring) -> Option<bool> {
    let Ring { n, centre, radius, out, y, z, .. } = *ring;
    let wall = Track::OnWall { centre, n, y, radius, up: BESIDE };
    let pieces = track::pieces(places(body, &wall)?, None, LEAST / radius);
    // (the wall of a plain bar is one piece, from its one seam to it)
    if pieces.len() < 2 {
        return Some(false);
    }
    let asked: Vec<([f64; 2], f64)> = pieces.iter().flat_map(|&piece| ASKED_AT.map(|share| (piece, share))).collect();
    let angle = |([a, b], share): ([f64; 2], f64)| a + (b - a) * share;
    let on_wall: Vec<Vec3> = asked.iter().map(|&at| Vec3::from(wall.at(angle(at)))).collect();
    let held = body.points_within_faces(&on_wall, TOUCH).ok().filter(|held| held.len() == asked.len())?;
    // (in from the line for a bar, out from it for a hole's wall)
    let behind = |at: ([f64; 2], f64)| {
        let radial = ring_foot(centre, radius, y, z, angle(at)).1;
        vadd(openings::between(at.0.map(|end| wall.at(end)), at.1), vscale(radial, -out * TOUCH))
    };
    let mut off = asked.iter().zip(&held).filter(|(_, held)| !**held).map(|(&at, _)| behind(at));
    Some(off.any(|p| matches!(body.classify_point(p.into()), Ok(PointClass::Inside))))
}

/// The arcs `runs` round a circle, each run on over the opening past it where that is a `slit`, and
/// those slits.
fn bridged(runs: Vec<[f64; 2]>, slit: impl Fn([f64; 2]) -> bool) -> (Vec<[f64; 2]>, Vec<[f64; 2]>) {
    use std::f64::consts::TAU;
    let count = runs.len();
    if matches!(runs[..], [[a, b]] if b - a >= TAU - 1e-9) {
        return (runs, Vec::new());
    }
    let open: Vec<[f64; 2]> = runs.iter().enumerate().map(|(i, &[_, to])| [to, to + (runs[(i + 1) % count][0] - to).rem_euclid(TAU)]).collect();
    let over: Vec<bool> = open.iter().map(|&open| slit(open)).collect();
    let slits: Vec<[f64; 2]> = open.iter().zip(&over).filter(|(_, over)| **over).map(|(open, _)| *open).collect();
    if slits.is_empty() {
        return (runs, slits);
    }
    let Some(last) = over.iter().position(|over| !over) else {
        return (runs.first().map(|&[a, _]| [a, a + TAU]).into_iter().collect(), slits);
    };
    // from the arc past an opening that stays
    let mut out: Vec<[f64; 2]> = Vec::new();
    let mut on = false;
    for i in (1..=count).map(|k| (last + k) % count) {
        let [a, b] = runs[i];
        match out.last_mut() {
            Some(arc) if on => arc[1] += (a - arc[1]).rem_euclid(TAU) + (b - a),
            _ => out.push([a, b]),
        }
        on = over[i];
    }
    (out, slits)
}

/// Whether the opening of `ring` between two angles is the slit of `body`, a tube rolled of sheet: right
/// through its wall and from one end to the other, no wider than a fillet's gap may be. A ring closes
/// over it (AlexanderMech, 10 Dec). A notch or a hole at the tube's foot, a keyway and a slot in a plate are
/// none: the bead stops there (B14-1).
fn is_slit(body: &Body, ring: &Ring, [from, to]: [f64; 2]) -> bool {
    if (to - from) * ring.radius > DEFAULT_REACH_MM {
        return false;
    }
    // the tube's inside and outside, about the ring's axis
    let radius = |f: usize| match face_surface(body, f)? {
        FaceSurface::Cylinder { origin, axis, radius } => {
            let along = arr(axis.vec());
            let off = cross(vsub(arr(origin), ring.centre), along);
            (dot(along, ring.n).abs() > 1.0 - 1e-6 && dot(off, off) <= TOUCH * TOUCH).then_some(radius)
        }
        _ => None,
    };
    let [inner, outer] = (0..body.face_count()).filter_map(radius).fold([f64::INFINITY, 0.0_f64], |[lo, hi], r| [lo.min(r), hi.max(r)]);
    if outer - inner <= 2.0 * BESIDE || (ring.radius - inner).abs().min((ring.radius - outer).abs()) > TOUCH {
        return false;
    }
    let Ok([low, high]) = levels_along_direction(body, ring.centre.into(), ring.n.into()) else { return false };
    let out = ring_foot(ring.centre, ring.radius, ring.y, ring.z, 0.5 * (from + to)).1;
    [low + BESIDE, high - BESIDE].into_iter().all(|h| {
        [inner + BESIDE, outer - BESIDE].into_iter().all(|r| {
            let p = vadd(ring.centre, vadd(vscale(ring.n, h), vscale(out, r)));
            matches!(body.classify_point(p.into()), Ok(PointClass::Outside))
        })
    })
}

/// Whether `angle` lies over one of `slits`, or beside it by less than its width: its sides run
/// parallel, so nearer the axis it takes a wider angle.
pub(super) fn over(slits: &[[f64; 2]], angle: f64) -> bool {
    slits.iter().any(|&[a, b]| (angle - (2.0 * a - b)).rem_euclid(std::f64::consts::TAU) < 3.0 * (b - a))
}

/// The stretches of a joint both its parts lie beside, each asked along its own line there (`on`): an
/// opening in one of them (a notch, a hole, a slot) starts and ends where an edge crosses its line, so
/// each piece between two such places is asked for once and none is missed, however short or far from
/// the joint's middle (B14-1). `ends`: a straight joint's; none round a ring. A joint nothing crosses is
/// one piece, with nothing asked of the kernel. `None` where a part rises over the joint (a rib of its
/// own) or bends away from it smoothly (a box section's rounded edge under a tube: no opening), or an
/// edge cannot be read: the kernel's bead then.
fn stretches(on: [(&Body, Track); 2], ends: Option<[f64; 2]>, least: f64) -> Option<Vec<[f64; 2]>> {
    stretches_within(on, ends, least, TOUCH)
}

/// [`stretches`], a part lying beside the joint where a face of it is within `near` of the line there.
fn stretches_within(on: [(&Body, Track); 2], ends: Option<[f64; 2]>, least: f64, near: f64) -> Option<Vec<[f64; 2]>> {
    let [a, b] = &on;
    let cuts = [crossings(a.0, &a.1)?, crossings(b.0, &b.1)?];
    let pieces = track::pieces(cuts.iter().flatten().map(|&(at, _)| at).collect(), ends, least);
    if pieces.len() < 2 {
        return Some(pieces);
    }
    let mut held = vec![true; pieces.len()];
    for ((body, track), cuts) in on.iter().zip(&cuts) {
        // (round a circle the last piece runs on to the first cut, a turn on)
        let rim = |t: f64| cuts.iter().any(|&(at, rim)| rim && (at == t || at + std::f64::consts::TAU == t));
        // each piece at its middle, and just in from its ends, where a face that bends away smoothly is
        // still within `TOUCH`, and so is the side of an opening the line only just runs into (a hole
        // that reaches a little under a web): there the edge crossed tells them apart
        let places = |&[a, b]: &[f64; 2]| {
            let step = (2.0 * least).min(0.5 * (b - a));
            [0.5 * (a + b), a + step, b - step].map(|t| Vec3::from(track.at(t)))
        };
        let asked: Vec<Vec3> = pieces.iter().flat_map(places).collect();
        let found = body.points_within_faces(&asked, near).ok().filter(|found| found.len() == asked.len())?;
        let asked = found.chunks(3).zip(asked.chunks(3));
        let mut unheld = Vec::new();
        for ((held, &[from, to]), (found, asked)) in held.iter_mut().zip(&pieces).zip(asked) {
            let (&[middle, start, end], Some(&p)) = (found, asked.first()) else { return None };
            if !middle {
                if start && !rim(from) || end && !rim(to) {
                    return None;
                }
                unheld.push(p);
            }
            *held &= middle;
        }
        if !all_outside(body, &unheld) {
            return None;
        }
    }
    Some(track::stretches(&pieces, &held, ends.is_none(), least))
}

/// Whether every one of `points` is outside `body`, asked all at once: a row of holes leaves as many
/// pieces as holes, and a point at a time each one reads the whole body again (#44336).
fn all_outside(body: &Body, points: &[Vec3]) -> bool {
    points.is_empty()
        || body.classify_points(points).is_ok_and(|found| found.len() == points.len() && found.iter().all(|c| *c == PointClass::Outside))
}

/// The places where an edge of `body` lying in the face of `track` crosses it. `None` where an edge has
/// no curve to read.
fn crossings(body: &Body, track: &Track) -> Option<Vec<(f64, bool)>> {
    // (`Body::edge_faces_and_points` runs its lines this close to a curved edge)
    let chord = (body.size() * 1e-3).max(1e-4);
    let mut out = Vec::new();
    for (e, (faces, points)) in body.edge_faces_and_points().iter().enumerate() {
        let points: Vec<[f64; 3]> = points.iter().map(|&p| arr(p)).collect();
        if !track.holds(&points, TOUCH) {
            continue;
        }
        let straight = matches!(body.edge_curve_kind(e), EdgeCurveKind::Line);
        if track.may_cross(&points, straight, chord) {
            let curve = body.edge_curve(e)?;
            let places = track.crossings(straight, curve.interval(), |t| curve.point(t).map(arr))?;
            let pair = <[u32; 2]>::try_from(faces.as_slice()).ok();
            out.extend(places.into_iter().map(|t| (t, pair)));
        }
    }
    Some(rims(body, track, out))
}

/// [`crossings`], the places alone.
fn places(body: &Body, track: &Track) -> Option<Vec<f64>> {
    Some(crossings(body, track)?.into_iter().map(|(at, _)| at).collect())
}

/// Each of the `places` on `track` with whether the two faces of `body` that meet in its edge there meet
/// at an angle ([`RIM`]), as a face and the side of an opening in it do. Not where either has no normal
/// there. The normals are asked all at once: one at a time, each reads the whole body again (#44336).
fn rims(body: &Body, track: &Track, places: Vec<(f64, Option<[u32; 2]>)>) -> Vec<(f64, bool)> {
    let asked: Vec<(usize, Vec3)> =
        places.iter().filter_map(|&(t, faces)| faces.map(|faces| faces.map(|f| (f as usize, Vec3::from(track.at(t)))))).flatten().collect();
    let mut normals = body.face_normals_at(&asked).unwrap_or_default().into_iter();
    let mut normal = || normals.next().flatten().map(arr);
    places.into_iter().map(|(t, faces)| (t, faces.is_some() && matches!((normal(), normal()), (Some(n), Some(m)) if dot(n, m) < RIM))).collect()
}

/// Whether both `bodies` lie all along the piece `[a, b]` of the corner `c`, each asked `off` out from it
/// across its own face.
pub(super) fn held_along(bodies: [&Body; 2], c: &StraightCorner, off: [f64; 2], [a, b]: [f64; 2]) -> bool {
    let on: Option<Vec<(&Body, Track)>> =
        (0..2).map(|i| Some((bodies[i], Track::Straight { root: c.root, along: c.along, way: vunit(c.toes[i])?, off: off[i] }))).collect();
    let Some(Ok(on)) = on.map(<[(&Body, Track); 2]>::try_from) else { return false };
    // (a piece nothing crosses is not asked for by `stretches`)
    let middle = |(body, track): &(&Body, Track)| {
        body.points_within_faces(&[Vec3::from(track.at(0.5 * (a + b)))], TOUCH).is_ok_and(|held| held.first() == Some(&true))
    };
    on.iter().all(middle) && matches!(stretches(on, Some([a, b]), LEAST).as_deref(), Some(&[[p, q]]) if p == a && q == b)
}

/// The edges of the outline of face `face` of `body`: its loop that reaches farthest along a joint (`along`: how
/// far along it a point is), the holes lying inside that.
pub(super) fn outline(body: &Body, face: usize, along: impl Fn([f64; 3]) -> f64) -> Option<Vec<u32>> {
    let edges = body.edge_faces_and_points();
    let reach = |edges_of: &Vec<(u32, bool)>| {
        let places = edges_of.iter().filter_map(|(e, _)| edges.get(*e as usize)).flat_map(|(_, points)| points).map(|&p| along(arr(p)));
        let [lo, hi] = places.fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], t| [lo.min(t), hi.max(t)]);
        hi - lo
    };
    let farthest = body.topology().face_edge_loops(face)?.into_iter().max_by(|a, b| reach(a).total_cmp(&reach(b)))?;
    Some(farthest.into_iter().map(|(e, _)| e).collect())
}

/// The outline of face `face` of `body` ([`outline`]) as lines on the face: how far along the straight joint
/// through `root` along the unit `along` each point lies, and how far out from it along the unit `way`.
pub(super) fn outline_beside(body: &Body, face: usize, [root, along, way]: [[f64; 3]; 3]) -> Option<Vec<Vec<[f64; 2]>>> {
    let line = Track::Straight { root, along, way, off: 0.0 };
    let edges = body.edge_faces_and_points();
    let on = |p: &Vec3| {
        let [t, out, _] = line.place(arr(*p));
        [t, out]
    };
    let of = outline(body, face, |p| line.place(p)[0])?;
    Some(of.into_iter().filter_map(|e| edges.get(e as usize)).map(|(_, points)| points.iter().map(on).collect()).collect())
}

/// Whether face `face` of `body` is a wall standing on a floor of normal `m`, its foot along the straight joint
/// through `root` along the unit `along`.
pub(crate) fn stands(body: &Body, face: usize, m: [f64; 3], on: [[f64; 3]; 2]) -> bool {
    foot_beside(body, face, on, |n| dot(n, m) < -0.999)
}

/// Whether an edge of face `face` of `body` lies on the straight joint through `root` along the unit `along`, beside a
/// flat face whose normal `looks` as asked.
fn foot_beside(body: &Body, face: usize, [root, along]: [[f64; 3]; 2], looks: impl Fn([f64; 3]) -> bool) -> bool {
    let side = face as u32;
    let on_joint = |p: &Vec3| {
        let w = vsub(arr(*p), root);
        let off = vsub(w, vscale(along, dot(w, along)));
        dot(off, off) <= TOUCH * TOUCH
    };
    let beside = |f: &u32| matches!(face_surface(body, *f as usize), Some(FaceSurface::Plane { normal, .. }) if looks(arr(normal.vec())));
    body.edge_faces_and_points()
        .iter()
        .any(|(faces, points)| faces.contains(&side) && points.iter().all(on_joint) && faces.iter().any(|f| *f != side && beside(f)))
}

/// How far out from its foot wall `face` of `body` (as [`stands`] has it, `None` for any other face) still
/// reaches at an end of its joint that its outline falls to from more than `leg` out: a gusset's nose. That is
/// the wall's own shape and no opening in it: the size that fits there is laid (W133). In one part with the other face
/// only a point there, where no leg fits (W797): at a nose the leg follows the wall's edge ([`super::plate_edge`]).
pub(crate) fn nose(body: &Body, face: usize, m: [f64; 3], [root, along, way]: [[f64; 3]; 3], ends: [f64; 2], leg: f64) -> Option<f64> {
    let apart = stands(body, face, m, [root, along]);
    if !apart && !foot_beside(body, face, [root, along], |n| dot(n, m) > 0.999) {
        return None;
    }
    let edges = outline_beside(body, face, [root, along, way])?;
    let low = track::falls_to_end(&edges, ends, leg, TOUCH)?;
    // (a face that goes on past the joint is the plate: the bead is cut along its side, [`ended_by_sides`])
    (apart || low <= TOUCH && edges.iter().flatten().all(|p| p[1] >= -TOUCH)).then_some(low)
}

/// How far out from the straight joint through `root` along the unit `along` face `face` of `body` reaches along the
/// unit `way`, openings in it apart: to its own edge, one at a slant to its near end ([`track::ledge`]). Edges no
/// more than `tol` out lie on the joint. `None` where the face has no outline to read.
pub(crate) fn own_edge(body: &Body, face: usize, on: [[f64; 3]; 3], ends: [f64; 2], tol: f64) -> Option<f64> {
    Some(track::ledge(&outline_beside(body, face, on)?, ends, tol))
}

/// Whether it is the shape of face `face` of `body` itself, and no opening in it, that takes the toe of a leg `leg`
/// out from the joint off it: the one place that says so, for parts that touch and parts a gap apart. Then the size
/// that fits is laid: at a wall that falls to a low end ([`nose`]). Along a plate's own edge the leg follows it
/// ([`super::plate_edge`]); where it cannot, beside one that [`slants`]: [`super::plate_edge::narrows`]. `m`: the other
/// face's normal; `on`, `ends`: the joint, as [`nose`] has it.
pub(crate) fn runs_off(body: &Body, face: usize, m: [f64; 3], on: [[f64; 3]; 3], ends: [f64; 2], leg: f64) -> bool {
    nose(body, face, m, on, ends, leg).is_some()
}

/// Whether the own outer edge of face `face` of `body` runs in under a toe `leg` out all along the joint: a plate 10
/// wide beside it at one end and 50 at the other. The size that fits its narrow end is laid; a notch, or a corner
/// cut off the plate, is an opening (AlexanderMech, 24 Dec). Not one that comes in to the joint itself (a round plate).
pub(super) fn slants(body: &Body, face: usize, on: [[f64; 3]; 3], ends: [f64; 2], leg: f64) -> bool {
    let edge = || track::ledge_along(&outline_beside(body, face, on)?, ends, TOUCH);
    edge().is_some_and(|edge| edge > MARK_HEIGHT && edge + TOUCH < leg)
}

/// A straight side of a plate that a straight joint crosses at an angle: the joint ends at it, and the bead, whose toe
/// would hang past it, is cut along it (AlexanderMech, 24 Dec).
#[derive(Clone)]
pub(super) struct PlateSide {
    /// Which end of the joint it is, 0 the start.
    end: usize,
    /// How far along the joint it crosses, and how far along it goes for each mm out.
    at: f64,
    per: f64,
    /// Through it, square to the plate, looking to the bead.
    plane: Plane,
}

impl PlateSide {
    /// Whether it is the joint's end `end`.
    pub(super) fn is_at(&self, end: usize) -> bool {
        self.end == end
    }

    /// Takes the stretches `runs` of the joint between `ends` up to it, where they stop only as the plate does so near the
    /// joint as it is asked at ([`BESIDE`]).
    pub(super) fn runs_up(&self, runs: &mut [[f64; 2]], ends: [f64; 2]) {
        let near = (self.per * BESIDE).abs() + 2.0 * LEAST;
        let run = if self.end == 0 { runs.first_mut() } else { runs.last_mut() };
        if let (Some(run), Some(&own)) = (run.and_then(|run| run.get_mut(self.end)), ends.get(self.end))
            && (*run - own).abs() <= near
        {
            *run = own;
        }
    }
}

/// `ends`, how far two parts reach along the straight joint through `root` along the unit `along`, only up to where it
/// runs out over a straight side of one of the `faces` at an angle; and the sides that lean in over it, which
/// the bead is cut along ([`cut_along`]). `ways`: the unit way out over each face.
pub(super) fn ended_by_sides(
    bodies: [&Body; 2],
    faces: [usize; 2],
    [root, along]: [[f64; 3]; 2],
    ways: [[f64; 3]; 2],
    mut ends: [f64; 2],
) -> ([f64; 2], Vec<PlateSide>) {
    let mut sides = Vec::new();
    for ((body, face), way) in bodies.into_iter().zip(faces).zip(ways) {
        let Some(edges) = outline_beside(body, face, [root, along, way]) else { continue };
        for (end, (side, inward)) in track::sides_across(&edges, ends, TOUCH).into_iter().zip([1.0, -1.0]).enumerate() {
            let (Some([at, per]), Some(own)) = (side.filter(|[_, per]| per.abs() > SQUARE_SIDE), ends.get_mut(end)) else { continue };
            // (the joint may end short of it: then it is no more than a corner the toe runs past)
            if inward * (at - *own) < -TOUCH {
                continue;
            }
            if inward * (at - *own) > 0.0 {
                *own = at;
            }
            let looking = vscale(vsub(along, vscale(way, per)), inward);
            if inward * per > 0.0
                && let Some(plane) = Plane::from_normal(Vec3::from(vadd(root, vscale(along, at))), looking)
            {
                sides.push(PlateSide { end, at, per, plane });
            }
        }
    }
    (ends, sides)
}

/// `bead` cut along `sides`; `None` where nothing is left of it.
pub(super) fn cut_along(bead: Body, sides: &[PlateSide]) -> Option<Body> {
    sides.iter().try_fold(bead, |bead, side| solidcraft_kernel::half_space(&bead, &side.plane, true).ok()?.0)
}

/// The stretch `[from, to]` of a joint without what of it lies beside `sides` nearer than [`BESIDE`] out.
fn clear_of([mut from, mut to]: [f64; 2], sides: &[PlateSide]) -> [f64; 2] {
    for side in sides {
        let at = side.at + side.per * BESIDE;
        if side.end == 0 { from = from.max(at + 2.0 * HAIR) } else { to = to.min(at - 2.0 * HAIR) }
    }
    [from, to]
}

/// Whether a side of the plate `face` of `body` that the joint runs out over leans in over it under a toe `leg` out: past
/// it the toe hangs in the air, where the bead is not cut along it.
pub(crate) fn leans_in(body: &Body, face: usize, on: [[f64; 3]; 3], ends: [f64; 2], leg: f64) -> bool {
    let Some(edges) = outline_beside(body, face, on) else { return false };
    // (the plate's own ends: at an opening the toe may run on over it)
    let mut sides = track::sides_across(&edges, [f64::NEG_INFINITY, f64::INFINITY], TOUCH).into_iter().zip(ends).zip([1.0, -1.0]);
    sides.any(|((side, end), inward)| side.is_some_and(|[at, per]| (at - end).abs() <= TOUCH && inward * per * leg > TOUCH))
}

/// Which of the `pieces` of `line` lie on `body`, or in its material where its face rises past the line (a web's
/// root radius). `None` where the kernel gives no answer.
fn lying(body: &Body, line: &Track, pieces: &[[f64; 2]]) -> Option<Vec<bool>> {
    let middles: Vec<Vec3> = pieces.iter().map(|&[a, b]| Vec3::from(line.at(0.5 * (a + b)))).collect();
    let held = body.points_within_faces(&middles, TOUCH).ok().filter(|held| held.len() == middles.len())?;
    let inside = |p: &Vec3| matches!(body.classify_point(*p), Ok(PointClass::Inside));
    Some(held.iter().zip(&middles).map(|(held, p)| *held || inside(p)).collect())
}

/// Whether the toe of a leg, `toe` out from the straight joint through `root` along the unit `along`, lies on
/// `body` somewhere along the stretches `runs` of the joint: over an opening beside that, which leaves the joint
/// itself whole, the bead runs on at its size and the user is told where ([`super::toe_openings`]); the size that
/// fits is for a toe off its face all along (AlexanderMech, 24 Dec). `ends`: how far both parts reach along the
/// joint. `off`: whether the face's own shape takes the toe off it ([`runs_off`]), asked only where the toe is off it at
/// one of them. `None` where an edge cannot be read.
pub(crate) fn rests(body: &Body, [root, along, toe]: [[f64; 3]; 3], ends: [f64; 2], runs: &[[f64; 2]], off: impl FnOnce() -> bool) -> Option<bool> {
    let line = Track::Straight { root, along, way: vunit(toe)?, off: dot(toe, toe).sqrt() };
    let pieces = track::pieces(places(body, &line)?, Some(ends), LEAST);
    let held = track::stretches(&pieces, &lying(body, &line, &pieces)?, false, LEAST);
    let over = |h: &[f64; 2]| runs.iter().any(|r| h[1].min(r[1]) - h[0].max(r[0]) > LEAST);
    let (Some(first), Some(last)) = (held.first(), held.last()) else { return Some(false) };
    let to_ends = first[0] <= ends[0] && last[1] >= ends[1];
    Some(held.iter().any(over) && (to_ends || !off()))
}

/// Whether `body` lies all along beside the straight joint `length` long from `root` along the unit `along`, on
/// its side `way`: no opening goes right through the joint.
pub(super) fn lies_beside(body: &Body, [root, along, way]: [[f64; 3]; 3], length: f64) -> bool {
    let line = Track::Straight { root, along, way, off: BESIDE };
    let held = || {
        let pieces = track::pieces(places(body, &line)?, Some([0.0, length]), LEAST);
        lying(body, &line, &pieces)
    };
    held().is_some_and(|held| !held.is_empty() && held.iter().all(|held| *held))
}

/// [`rests`] of the toe that runs along the circle `line` of radius `radius`, over the arcs `runs`.
pub(super) fn rests_round(body: &Body, line: &Track, radius: f64, runs: &[[f64; 2]]) -> Option<bool> {
    use std::f64::consts::TAU;
    let least = LEAST / radius;
    let pieces = track::pieces(places(body, line)?, None, least);
    let held = track::stretches(&pieces, &lying(body, line, &pieces)?, true, least);
    let shared = |h: &[f64; 2], r: &[f64; 2]| [-TAU, 0.0, TAU].iter().any(|k| (h[1] + k).min(r[1]) - (h[0] + k).max(r[0]) > least);
    Some(held.iter().any(|h| runs.iter().any(|r| shared(h, r))))
}

/// How far face `face` of `body` reaches all round from the foot of `ring` on it, notches in its outline apart.
/// `None` for a bead inside the ring.
pub(super) fn room_round(body: &Body, face: usize, ring: &Ring) -> Option<f64> {
    let on = |p: [f64; 3]| {
        let w = vsub(p, ring.centre);
        [dot(w, ring.y), dot(w, ring.z)]
    };
    let edges = body.edge_faces_and_points();
    let of = outline(body, face, |p| on(p)[0]).filter(|_| ring.out > 0.0)?;
    let points: Vec<[f64; 2]> = of.into_iter().filter_map(|e| edges.get(e as usize)).flat_map(|(_, points)| points).map(|&p| on(arr(p))).collect();
    Some(track::reach_all_round(&points) - ring.radius)
}

/// Whether one of `points`, places along a toe, lies on `body`: past an opening under the others the bead runs on.
/// For a toe on a face [`rests`] does not read (along a cylinder, round a bend).
pub(super) fn some_touch(body: &Body, points: &[[f64; 3]]) -> bool {
    let points: Vec<Vec3> = points.iter().map(|&p| p.into()).collect();
    body.points_within_faces(&points, TOUCH).is_ok_and(|on| on.iter().any(|on| *on))
}

/// Whether nothing of `body` stands over `p`, a point on an edge of its face of normal `n` there: the edge of an
/// opening or of the face itself, not the foot of a rib.
fn open_over(body: &Body, p: [f64; 3], n: [f64; 3]) -> bool {
    matches!(body.classify_point(vadd(p, vscale(n, BESIDE)).into()), Ok(PointClass::Outside))
}

/// A ring fillet's section `region` (x up the ring's axis from the flat face, y out from the axis)
/// turned along each of the arcs `runs`, as one body. `inside`: a point in the section.
pub(super) fn turned(ring: &Ring, region: &Region2, runs: &[[f64; 2]], inside: [f64; 2]) -> Option<Body> {
    let arc = |&[a, b]: &[f64; 2]| -> Option<Body> {
        let [start, middle] = [a, 0.5 * (a + b)].map(|t| ring_foot(ring.centre, ring.radius, ring.y, ring.z, t).1);
        let frame = Plane { origin: Vec3::from(ring.centre), x: Vec3::from(ring.n), y: Vec3::from(start) };
        let within = vadd(ring.centre, vadd(vscale(ring.n, inside[0]), vscale(middle, inside[1])));
        // (which way a revolve turns depends on the side of the axis its section lies on: both tried)
        [1.0, -1.0].into_iter().find_map(|sign| {
            let mut made = revolve(&frame, std::slice::from_ref(region), Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), sign * (b - a)).ok()?;
            let piece = made.pop().filter(|_| made.is_empty())?;
            piece.contains(within.into()).then_some(piece)
        })
    };
    solidcraft_kernel::ops::join_pieces(runs.iter().map(arc).collect::<Option<Vec<Body>>>()?).ok()?
}

/// Where a bead made directly lies on its joint, the line `joint` of `length`: the middle of its first
/// stretch, and how many stretches it is in and how long they are together where an opening stops it.
/// `None` where none of its edges is on the joint.
fn laid_along(bead: &Body, joint: &Track, length: f64) -> Option<([f64; 3], Option<(usize, f64)>)> {
    let (mut first, mut count, mut laid) = (None, 0, 0.0);
    for (_, points) in bead.edge_faces_and_points() {
        let points: Vec<[f64; 3]> = points.into_iter().map(arr).collect();
        let Some(long) = joint.length_along(&points, TOUCH) else { continue };
        first = first.or(points.get((points.len() - 1) / 2).zip(points.get(points.len() / 2)).map(|(&p, &q)| vscale(vadd(p, q), 0.5)));
        count += 1;
        laid += long;
    }
    // (an opening is no narrower than `BESIDE`; a stretch's edge may be in halves, its body is not)
    let stopped = (laid < length - 0.5 * BESIDE).then(|| (bead.lumps().map_or(count, |lumps| lumps.len()), laid));
    first.map(|at| (at, stopped))
}

/// The beads of `size` and `face` with square ends along `lines`, pieces of the one straight corner
/// between the flat faces `on` (each its place in `parts` and its face, the first leg's first), as one
/// body of one prism a line. `None` where the faces are not flat, a line is not on their corner, two
/// lines touch, the height is near the kernel's bound, or a leg is not proved on its face all along
/// its line: the kernel's bead then builds or refuses it.
pub(crate) fn straight_lengths(
    parts: &[&Body],
    on: [(usize, usize); 2],
    size: FilletSize,
    face: FilletFace,
    lines: &[[[f64; 3]; 2]],
) -> Option<Body> {
    lengths_ended(parts, on, size, face, lines, [End::Square; 2])
}

/// [`straight_lengths`] with the ends of each line, from its first point, shaped as `ends`: within the line,
/// however short it is ([`crate::weld_float::prism_ended`]).
pub(crate) fn lengths_ended(
    parts: &[&Body],
    on: [(usize, usize); 2],
    size: FilletSize,
    face: FilletFace,
    lines: &[[[f64; 3]; 2]],
    ends: [End; 2],
) -> Option<Body> {
    let _span = solidcraft_profile::span("weld", "straight_lengths");
    let named: Vec<(&str, &Body)> = parts.iter().map(|&b| ("", b)).collect();
    let flat = |(part, f): (usize, usize)| -> Option<([f64; 3], [f64; 3])> {
        match face_surface(parts.get(part)?, f)? {
            FaceSurface::Plane { normal, point } => Some((arr(point), arr(normal.vec()))),
            _ => None,
        }
    };
    let [(p, n), (q, m)] = [flat(on[0])?, flat(on[1])?];
    // (an opening beside the lines is no matter, one right through the joint under a line is: `leg_held`)
    let c = corner_with_openings([p, q], [(on[0].0, on[0].1, n), (on[1].0, on[1].1, m)], &named, size, face, None, false)?;
    // (its leg follows the plate's edge somewhere: cut from the whole bead, [`super::lengths`])
    if c.follow.is_some() || !height_fits(&c, face) {
        return None;
    }
    // each line as how far along the corner it runs
    let mut spans = lines
        .iter()
        .map(|line| {
            let along = line.map(|e| dot(vsub(e, c.root), c.along));
            let off = |k: usize| {
                let w = vsub(vsub(line[k], c.root), vscale(c.along, along[k]));
                dot(w, w).sqrt()
            };
            let span = [along[0].min(along[1]), along[0].max(along[1])];
            (off(0).max(off(1)) <= HAIR && span[0] >= c.from - HAIR && span[1] <= c.to + HAIR && span[1] - span[0] > HAIR).then_some(span)
        })
        .collect::<Option<Vec<[f64; 2]>>>()?;
    spans.sort_by(|a, b| a[0].total_cmp(&b[0]));
    if spans.windows(2).any(|w| w[1][0] - w[0][1] < TOUCH) {
        return None;
    }
    let clear = |span: [f64; 2]| Some(clear_of(span, &c.sides)).filter(|[from, to]| to - from > LEAST);
    let held = |span: [f64; 2]| (0..2).all(|i| leg_held(parts[on[i].0], on[i].1, &c, c.toes[i], span));
    if !spans.iter().all(|&span| clear(span).is_some_and(held)) {
        return None;
    }
    let turned = lines.first().is_some_and(|line| dot(vsub(line[1], line[0]), c.along) < 0.0);
    let ends = if turned { [ends[1], ends[0]] } else { ends };
    // the way out of the joint, square to the line between the toes
    let [a, b] = c.toes.map(|toe| Vec2::new(dot(toe, arr(c.frame.x)), dot(toe, arr(c.frame.y))));
    let out = cad_geom::section_points::out_by_reciprocal(a, b);
    let mut pieces: Vec<Body> = Vec::with_capacity(spans.len());
    for &[from, to] in &spans {
        // (a length as long as the first one is that one moved along)
        let piece = match (pieces.first(), spans.first()) {
            (Some(one), Some(&[a, b])) if ((to - from) - (b - a)).abs() <= 1e-9 => {
                transform(one, Vec3::from(vscale(c.along, from - a)), Vec3::ZERO, Vec3::from(c.along), 0.0).ok()?
            }
            _ => crate::weld_float::prism_ended(&c.frame, &c.region, out, [from, to], ends).ok()?,
        };
        pieces.push(piece);
    }
    cut_along(solidcraft_kernel::ops::join_pieces(pieces).ok()??, &c.sides)
}

/// [`straight_lengths`] round the ring where a round part stands square on a flat face (`on`: the
/// two faces, the first leg's first): one body, a piece of the whole ring's bead for each of `spans`,
/// fractions of the closed path `points` from its start; two that touch over that start are one.
/// `None` where the faces make no such ring, `points` do not run round it, two lengths touch
/// elsewhere, or a leg is not proved on its face all the way round.
pub(crate) fn ring_lengths(
    parts: &[&Body],
    on: [(usize, usize); 2],
    size: FilletSize,
    face: FilletFace,
    points: &[[f64; 3]],
    spans: &[[f64; 2]],
) -> Option<Body> {
    use super::{on_face, ring_joint, straight_section};
    use std::f64::consts::TAU;
    let _span = solidcraft_profile::span("weld", "ring_lengths");
    let named: Vec<(&str, &Body)> = parts.iter().map(|&b| ("", b)).collect();
    let (&start, &next) = (points.first()?, points.get(1)?);
    let read = |(part, f): (usize, usize)| on_face(parts.get(part)?, f, start, TOUCH);
    let [(p, n), (q, m)] = [read(on[0])?, read(on[1])?];
    let ring = ring_joint([p, q], [(on[0].0, on[0].1, n), (on[1].0, on[1].1, m)], &named)?;
    // (a throat's legs as the whole ring has them, longer where the face dips; and room for a bead on
    // a hole's wall, clear of the axis)
    let (dip, high) = match face {
        FilletFace::Flat => (0.0, 0.0),
        FilletFace::Convex { height } => (0.0, height),
        FilletFace::Concave { depth } => (depth, 0.0),
    };
    let legs = match size {
        FilletSize::Legs(legs) => legs,
        FilletSize::Throat(a) => [(a + dip) * std::f64::consts::SQRT_2; 2],
    };
    let (across, up) = (legs[ring.flat], legs[1 - ring.flat]);
    if (ring.out < 0.0 && across + high >= ring.radius) || !ring_held(parts, on, &ring, [across, up]) {
        return None;
    }
    // where round the ring each point of the path is, and which way the path runs
    let place = |p: [f64; 3]| {
        let v = vsub(p, ring.centre);
        (dot(v, ring.y), dot(v, ring.z), dot(v, ring.n))
    };
    let off = |&p: &[f64; 3]| {
        let (y, z, high) = place(p);
        ((y * y + z * z).sqrt() - ring.radius).abs().max(high.abs()) > TOUCH
    };
    let angle = |p: [f64; 3]| {
        let (y, z, _) = place(p);
        z.det_atan2(y)
    };
    let from = angle(start);
    let step = (angle(next) - from).det_sin();
    if points.iter().any(off) || step.abs() <= 1e-9 {
        return None;
    }
    let mut spans = spans.to_vec();
    spans.sort_by(|a, b| a[0].total_cmp(&b[0]));
    if spans.len() > 1
        && let (Some(&[first, to]), Some(&[_, end])) = (spans.first(), spans.last())
        && first <= 1e-9
        && end >= 1.0 - 1e-9
    {
        spans.remove(0);
        spans.last_mut()?[1] = 1.0 + to;
    }
    let around = TAU * ring.radius;
    let (&[first, one_end], &[_, end]) = (spans.first()?, spans.last()?);
    let whole = spans.len() == 1 && one_end - first >= 1.0 - 1e-9;
    let apart = |gap: f64| gap * around >= TOUCH;
    if spans.iter().any(|[a, b]| (b - a) * around <= HAIR)
        || !spans.windows(2).all(|w| apart(w[1][0] - w[0][1]))
        || !(whole || apart(first + 1.0 - end))
    {
        return None;
    }
    let turns = |t: f64| from + step.signum() * t * TAU;
    let runs: Vec<[f64; 2]> = spans.iter().map(|&[a, b]| if step > 0.0 { [turns(a), turns(b)] } else { [turns(b), turns(a)] }).collect();
    let toes = [Vec2::new(0.0, ring.radius + ring.out * across), Vec2::new(up, ring.radius)];
    let region = straight_section(Vec2::new(0.0, ring.radius), toes, face, None)?;
    turned(&ring, &region, &runs, [0.1 * up, ring.radius + ring.out * 0.1 * across])
}

/// Whether a bead round `ring` with legs `across` the flat face and `up` the round one can be laid on its faces
/// `on`, as [`leg_held`]: both lie beside the joint all the way round, nothing stands where the legs lie, and
/// each toe rests on its face ([`rests_round`]). Not sampled.
fn ring_held(parts: &[&Body], on: [(usize, usize); 2], ring: &Ring, [across, up]: [f64; 2]) -> bool {
    let place = |p: Vec3| {
        let v = vsub(arr(p), ring.centre);
        let high = dot(v, ring.n);
        (vsub(v, vscale(ring.n, high)), high)
    };
    let far = |v: [f64; 3]| dot(v, v).sqrt();
    // the nearest to the axis and the farthest from it a straight piece of an edge comes
    let from_axis = |a: Vec3, b: Vec3| {
        let (a, b) = (place(a).0, place(b).0);
        let d = vsub(b, a);
        let t = if dot(d, d) > 0.0 { (-dot(a, d) / dot(d, d)).clamp(0.0, 1.0) } else { 0.0 };
        [far(vadd(a, vscale(d, t))), far(a).max(far(b))]
    };
    let heights = |a: Vec3, b: Vec3| {
        let (a, b) = (place(a).1, place(b).1);
        [a.min(b), a.max(b)]
    };
    let on_foot = |p: &Vec3| {
        let (v, high) = place(*p);
        (far(v) - ring.radius).abs() <= TOUCH && high.abs() <= TOUCH
    };
    // (the middles of the pieces of an edge of face `i` that enter the band)
    let entering = |i: usize, [lo, hi]: [f64; 2]| -> Vec<Vec3> {
        let (body, face) = (parts[on[i].0], on[i].1 as u32);
        // (`Body::edge_faces_and_points` runs its lines this close to a curved edge)
        let chord = (body.size() * 1e-3).max(1e-4);
        // (a round face's own seam has it on both sides, and the foot is where the legs start)
        let edges = body.edge_faces_and_points();
        let own = edges
            .iter()
            .enumerate()
            .filter(|(_, (faces, points))| faces.contains(&face) && faces.iter().any(|&f| f != face) && !points.iter().all(on_foot));
        own.filter_map(|(e, (_, points))| {
            let grown = if matches!(body.edge_curve_kind(e), EdgeCurveKind::Line) { 0.0 } else { chord };
            points.windows(2).find_map(|w| {
                let &[a, b] = w else { return None };
                let [near, away] = if i == ring.flat { from_axis(a, b) } else { heights(a, b) };
                (near < hi - HAIR + grown && away > lo + HAIR - grown).then_some((a + b) * 0.5)
            })
        })
        .collect()
    };
    let round = 1 - ring.flat;
    let beside = |far: f64| if ring.out > 0.0 { [ring.radius, ring.radius + far] } else { [ring.radius - far, ring.radius] };
    if !entering(ring.flat, beside(BESIDE)).is_empty() || !entering(round, [0.0, BESIDE]).is_empty() {
        return false;
    }
    let body = |i: usize| parts[on[i].0];
    let way_out = |p: Vec3| vunit(place(p).0).map_or(ring.n, |out| vscale(out, ring.out));
    let open = entering(ring.flat, beside(across)).into_iter().all(|p| open_over(body(ring.flat), arr(p), ring.n))
        && entering(round, [0.0, up]).into_iter().all(|p| open_over(body(round), arr(p), way_out(p)));
    let whole = [[0.0, std::f64::consts::TAU]];
    let (centre, n, y) = (ring.centre, ring.n, ring.y);
    let toes = [
        (ring.flat, Track::OnFlat { centre, n, y, radius: ring.radius + ring.out * TOE_ASKED * across }),
        (round, Track::OnWall { centre, n, y, radius: ring.radius, up: TOE_ASKED * up }),
    ];
    open && toes.iter().all(|(i, line)| rests_round(body(*i), line, ring.radius, &whole) == Some(true))
}

/// What [`crate::weld_fillet::fillet_weld`] tells of one joint, for a bead made directly.
pub(super) struct Told {
    /// Its angle and size notices, but a concave face's short throat, which the direct build tells
    /// itself.
    pub(super) notices: Vec<FilletNotice>,
    /// How long the joint is (mm).
    pub(super) length: f64,
    /// The bead stops where a part ends before the other part's edge does.
    pub(super) stops: Option<FilletNotice>,
    /// The bead stops at a hole or a notch in the joint's path and goes on past it.
    pub(super) gap: Option<FilletNotice>,
}

/// [`Told`] for joint `joint` of the weld `s`, picked as `pick` and made directly as `bead` at
/// `size`. `None` for a joint that is neither between two flat faces nor
/// round a cylinder standing square on one.
pub(super) fn told(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    pick: &FilletPick,
    bead: &Body,
    size: FilletSize,
    face: FilletFace,
    level: Level,
    joint: usize,
) -> Option<Told> {
    let (pair, on) = joint_faces(pick, parts)?;
    let surface = |i: usize| face_surface(parts[on[i].0].1, on[i].1);
    let one_part = on[0].0 == on[1].0;
    let mut stops = None;
    let gap = |stopped: Option<(usize, f64)>| stopped.map(|(stretches, length)| FilletNotice::StopsAtGap { joint, stretches, length });
    // the cosine of the angle between the faces, a point on the joint (a straight one's middle, or its
    // first stretch's where an opening stops the bead), its length, and what stops it
    let (lean, at, length, stopped) = match (surface(0)?, surface(1)?) {
        (FaceSurface::Plane { .. }, FaceSurface::Plane { .. }) => {
            let (n, m) = (on[0].2, on[1].2);
            let along = vunit(cross(n, m))?;
            let up = vunit(vsub(m, vscale(n, dot(n, m))))?;
            let root = vadd(pair[0], vscale(up, dot(vsub(pair[1], pair[0]), m) / dot(up, m)));
            let edges = bead.edge_faces_and_points();
            let [lo, hi] = edges
                .iter()
                .flat_map(|(_, points)| points)
                .map(|&p| dot(vsub(arr(p), root), along))
                .fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], t| [lo.min(t), hi.max(t)]);
            // the parts' edges along the joint
            let mut edges_along: Vec<[f64; 2]> = Vec::new();
            // (and whether both faces go on past the bead at an end: an opening there stops it)
            let mut past = [true; 2];
            for (part, face, n) in on {
                // (over a plate's side that the joint crosses at an angle the plate ends, though it goes on beside the bead)
                let sides =
                    outline_beside(parts[part].1, face, [root, along, cross(n, along)]).map(|edges| track::sides_across(&edges, [lo, hi], TOUCH));
                let ended = sides.map_or([false; 2], |[first, last]| {
                    let at = |side: Option<[f64; 2]>, end: f64| side.is_some_and(|[at, per]| per.abs() > SQUARE_SIDE && (at - end).abs() <= TOUCH);
                    [at(first, lo), at(last, hi)]
                });
                let across = cross(n, along);
                let mut reach = [f64::INFINITY, f64::NEG_INFINITY];
                for (faces, points) in parts[part].1.edge_faces_and_points() {
                    if !faces.contains(&(face as u32)) {
                        continue;
                    }
                    let at: Vec<[f64; 2]> = points.into_iter().map(|p| vsub(arr(p), root)).map(|w| [dot(w, along), dot(w, across)]).collect();
                    reach = at.iter().fold(reach, |[lo, hi], p| [lo.min(p[0]), hi.max(p[0])]);
                    if at.iter().all(|p| p[1].abs() <= TOUCH) {
                        edges_along.push(at.iter().fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], p| [lo.min(p[0]), hi.max(p[0])]));
                    }
                }
                past = [past[0] && !ended[0] && reach[0] < lo - TOUCH, past[1] && !ended[1] && reach[1] > hi + TOUCH];
            }
            // (one edge as long as the joint: the joint is that edge, whatever runs on past it)
            let whole = edges_along.iter().any(|e| (e[0] - lo).abs() <= TOUCH && (e[1] - hi).abs() <= TOUCH);
            let longer = edges_along.iter().find(|e| e[0] <= lo + TOUCH && e[1] >= hi - TOUCH).filter(|_| !one_part && !whole);
            stops = longer.map(|e| FilletNotice::StopsAtPartEnd { joint, length: hi - lo, edge_length: e[1] - e[0] });
            let middle = vadd(root, vscale(along, 0.5 * (lo + hi)));
            let laid = laid_along(bead, &Track::Straight { root, along, way: up, off: 0.0 }, hi - lo).filter(|(_, stopped)| stopped.is_some());
            // (an opening at the joint's end, B1-15: an edge of one part runs on over it, both faces beside it)
            let cut_short = stops.is_some()
                && edges_along
                    .iter()
                    .any(|e| (past[0] && e[0] < lo - TOUCH && e[1] >= hi - TOUCH) || (past[1] && e[1] > hi + TOUCH && e[0] <= lo + TOUCH));
            // (or past which no stretch had room for the leg, or one it stops short of: told alike, the path
            // going on over them)
            let path = longer.filter(|_| laid.is_none()).and_then(|&ends| {
                let ways = [up, vunit(vsub(n, vscale(m, dot(n, m))))?];
                let runs = straight_runs([parts[on[0].0].1, parts[on[1].0].1], root, along, ways, ends)?;
                let left_out = runs.iter().any(|run| run[0] >= hi || run[1] <= lo) || runs.last()?[1] > hi + BESIDE || runs.first()?[0] < lo - BESIDE;
                left_out.then_some(runs.last()?[1] - runs.first()?[0])
            });
            let cut_short = cut_short || path.is_some();
            if cut_short {
                stops = None;
            }
            let (at, stopped) = laid.unwrap_or((middle, cut_short.then_some((1, hi - lo))));
            (-dot(n, m), at, path.unwrap_or(hi - lo), stopped)
        }
        (flat, round) => {
            let (i, origin, axis, radius) = match (flat, round) {
                (FaceSurface::Plane { .. }, FaceSurface::Cylinder { origin, axis, radius }) => (0, arr(origin), arr(axis.vec()), radius),
                (FaceSurface::Cylinder { origin, axis, radius }, FaceSurface::Plane { .. }) => (1, arr(origin), arr(axis.vec()), radius),
                _ => return None,
            };
            let n = on[i].2;
            if dot(axis, n).abs() < 1.0 - 1e-6 {
                return None;
            }
            let centre = vadd(origin, vscale(axis, dot(vsub(pair[i], origin), n) / dot(axis, n)));
            let v = vsub(pair[1 - i], centre);
            let y = vunit(vsub(v, vscale(n, dot(v, n))))?;
            // (a bend's own arc, no opening beside it)
            let length = super::tight_bends::length(pick, parts, size, face).unwrap_or(std::f64::consts::TAU * radius);
            let laid = laid_along(bead, &Track::OnFlat { centre, n, y, radius }, length).filter(|(_, stopped)| stopped.is_some());
            let (at, stopped) = laid.unwrap_or((vadd(centre, vscale(y, radius)), None));
            (0.0, at, length, stopped)
        }
    };
    let weld = FilletWeld {
        part: parts[on[0].0].1,
        others: if one_part { Vec::new() } else { vec![parts[on[1].0].1] },
        picks: vec![*pick],
        size,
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
        concavity: s.tolerances.get(Deviation::Concavity.key()).copied(),
        convexity: s.tolerances.get(Deviation::Convexity.key()).copied(),
        second: None,
    };
    let foot = FootJoint { lean, at, bodies: [0, usize::from(!one_part)], faces: [on[0].1, on[1].1] };
    let mut notices = foot_told(&weld, &[foot], joint - 1);
    notices.retain(|n| !matches!(n, FilletNotice::ConcavityPastStandard { .. }));
    // (blended toes run out along the parts)
    notices.retain(|n| !(s.blend_toes && matches!(n, FilletNotice::ToeAngleUnderStandard { .. })));
    Some(Told { notices, length, stops, gap: gap(stopped) })
}

/// Whether the kernel's bead between two parts takes the face's height here: under `(c / 2)
/// tan(β / 2)` concave and `(c / 2) tan((90° - β) / 2)` convex at both toes, `c` the chord from toe to
/// toe and `β` its angle to the leg there (its `FootBlend::bound_over`).
fn height_fits(c: &StraightCorner, face: FilletFace) -> bool {
    let (height, convex) = match face {
        FilletFace::Flat => return true,
        FilletFace::Convex { height } => (height, true),
        FilletFace::Concave { depth } => (depth, false),
    };
    height_room(c.toes, convex).is_some_and(|room| height <= BOUND_SHARE * room)
}

/// That most: the height at which a convex face stands square on a part at one of the `toes` (each from
/// the root), or the depth at which a concave one runs along it there.
pub(super) fn height_room(toes: [[f64; 3]; 2], convex: bool) -> Option<f64> {
    let chord = vsub(toes[1], toes[0]);
    let half = 0.5 * dot(chord, chord).sqrt();
    let at = |toe: [f64; 3], to: [f64; 3]| {
        let angle = dot(vunit(vscale(toe, -1.0))?, vunit(to)?).clamp(-1.0, 1.0).det_acos();
        let room = if convex { std::f64::consts::FRAC_PI_2 - angle } else { angle };
        Some(half * (0.5 * room).det_tan())
    };
    Some(at(toes[0], chord)?.min(at(toes[1], vscale(chord, -1.0))?))
}

/// Whether the leg from the corner `c` to `toe` (from its root) can be laid on face `face` of `body` along
/// `span`: the face lies beside the joint all along it (no edge of it comes that near, and its middle is there),
/// and nothing of the part stands where the leg lies. An opening under the leg that leaves the joint whole does
/// not stop it: that its toe rests on the face somewhere along the joint is `c`'s to know ([`rests`]). Not
/// sampled along the joint: an opening between two samples would pass.
fn leg_held(body: &Body, face: usize, c: &StraightCorner, toe: [f64; 3], [from, to]: [f64; 2]) -> bool {
    let Some(way) = vunit(toe) else { return false };
    let leg = dot(toe, way);
    // (`Body::edge_faces_and_points` runs its lines this close to a curved edge)
    let chord = (body.size() * 1e-3).max(1e-4);
    let at = |p: Vec3| {
        let w = vsub(arr(p), c.root);
        [dot(w, c.along), dot(w, way)]
    };
    let Some(FaceSurface::Plane { normal, .. }) = face_surface(body, face) else { return false };
    let edges = body.edge_faces_and_points();
    // (the middle of a piece of each edge that comes less than `far` out from the joint)
    let entering = |far: f64| -> Vec<[f64; 3]> {
        let own = edges.iter().enumerate().filter(|(_, (faces, _))| faces.contains(&(face as u32)));
        own.filter_map(|(e, (_, points))| {
            let grown = if matches!(body.edge_curve_kind(e), EdgeCurveKind::Line) { 0.0 } else { chord };
            let (lo, hi) = ([from + HAIR - grown, HAIR - grown], [to - HAIR + grown, far + grown]);
            points.windows(2).find_map(|w| {
                let &[p, q] = w else { return None };
                enters(at(p), at(q), lo, hi).then_some(arr((p + q) * 0.5))
            })
        })
        .collect()
    };
    let middle = vadd(c.root, vadd(vscale(c.along, 0.5 * (from + to)), vscale(way, BESIDE)));
    entering(BESIDE).is_empty()
        && entering(leg).into_iter().all(|p| open_over(body, p, arr(normal.vec())))
        && body.point_lies_on_face(face, middle.into(), TOUCH).ok().flatten().is_some()
}

/// Whether the straight line from `p` to `q` enters the open rectangle from `lo` to `hi`.
fn enters(p: [f64; 2], q: [f64; 2], lo: [f64; 2], hi: [f64; 2]) -> bool {
    let (mut a, mut b) = (0.0_f64, 1.0_f64);
    for ((p, q), (lo, hi)) in p.into_iter().zip(q).zip(lo.into_iter().zip(hi)) {
        let d = q - p;
        if d.abs() < 1e-12 {
            if p <= lo || p >= hi {
                return false;
            }
            continue;
        }
        let (s, t) = ((lo - p) / d, (hi - p) / d);
        (a, b) = (a.max(s.min(t)), b.min(s.max(t)));
    }
    a < b
}
