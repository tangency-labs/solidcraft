//! Lengths of a straight fillet between two flat faces (From/To, intermittent) made as the whole one
//! is, as prisms ([`super::quick_fillet`]), for [`crate::weld_fillet`], which lays the lengths and
//! tells their notices whichever way they are made (W202).

use cad_geom::det::DetMath;
use cad_geom::track::{self, Track};
use solidcraft_kernel::api::{Plane, Region2, Vec2, Vec3};
use solidcraft_kernel::bead::End;
use solidcraft_kernel::{Body, EdgeCurveKind, FaceSurface, PointClass, extrude_planar_regions, face_surface, revolve, transform};

use super::{Ring, StraightCorner, TOUCH, arr, corner_with_openings, cross, dot, joint_faces, ring_foot, vadd, vscale, vsub, vunit};
use crate::weld::WeldSettings;
use crate::weld_fillet::{FilletFace, FilletNotice, FilletPick, FilletSize, FilletWeld, FootJoint, OutsideCorner, OutsideCorners, foot_told};
use crate::weld_tolerance::{Deviation, Family, Level};

/// The rounding (mm) two numbers read off the parts for one place may differ by.
const HAIR: f64 = 1e-4;

/// The share of the kernel's own bound on a face's height a prism is made up to: past it the kernel
/// decides, and names the height that fits.
const BOUND_SHARE: f64 = 0.99;

/// How far off a joint a part is asked whether it lies beside it (mm): past [`TOUCH`], or the edge of
/// an opening right on the joint still answers for the part.
pub(super) const BESIDE: f64 = 2.0 * TOUCH;
/// The shortest stretch of a joint a bead is laid on (mm), a straight corner's own least.
const LEAST: f64 = 0.1;
/// The cosine of the angle two faces meet at past which the edge between them is an opening's rim, not
/// a bend's: a slope that falls away more than `TOUCH` over the 2 `LEAST` it is asked at.
const RIM: f64 = 0.97;

/// The stretches of a straight joint between `ends` (along the unit `along` from `root`) that both
/// `bodies` lie beside, each across its own way in `ways` ([`stretches`]).
pub(super) fn straight_runs(bodies: [&Body; 2], root: [f64; 3], along: [f64; 3], ways: [[f64; 3]; 2], ends: [f64; 2]) -> Option<Vec<[f64; 2]>> {
    let [a, b] = ways.map(|way| Track::Straight { root, along, way, off: BESIDE });
    stretches([(bodies[0], a), (bodies[1], b)], Some(ends), LEAST)
}

/// The arcs of `ring`, as angles from its `y`, that its flat part and its round one (`bodies`, in that
/// order) both lie beside; one from an angle to itself a turn on where nothing opens it.
pub(super) fn ring_runs(bodies: [&Body; 2], ring: &Ring) -> Option<Vec<[f64; 2]>> {
    let Ring { n, centre, radius, out, y, .. } = *ring;
    let flat = Track::OnFlat { centre, n, y, radius: radius + out * BESIDE };
    let wall = Track::OnWall { centre, n, y, radius, up: BESIDE };
    stretches([(bodies[0], flat), (bodies[1], wall)], None, LEAST / radius)
}

/// The stretches of a joint both its parts lie beside, each asked along its own line there (`on`): an
/// opening in one of them (a notch, a hole, a slot) starts and ends where an edge crosses its line, so
/// each piece between two such places is asked for once and none is missed, however short or far from
/// the joint's middle (B14-1). `ends`: a straight joint's; none round a ring. A joint nothing crosses is
/// one piece, with nothing asked of the kernel. `None` where a part rises over the joint (a rib of its
/// own) or bends away from it smoothly (a box section's rounded edge under a tube: no opening), or an
/// edge cannot be read: the kernel's bead then.
fn stretches(on: [(&Body, Track); 2], ends: Option<[f64; 2]>, least: f64) -> Option<Vec<[f64; 2]>> {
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
        let found = body.points_within_faces(&asked, TOUCH).ok().filter(|found| found.len() == asked.len())?;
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
    let _span = solidcraft_profile::span("weld", "straight_lengths");
    let named: Vec<(&str, &Body)> = parts.iter().map(|&b| ("", b)).collect();
    let flat = |(part, f): (usize, usize)| -> Option<([f64; 3], [f64; 3])> {
        match face_surface(parts.get(part)?, f)? {
            FaceSurface::Plane { normal, point } => Some((arr(point), arr(normal.vec()))),
            _ => None,
        }
    };
    let [(p, n), (q, m)] = [flat(on[0])?, flat(on[1])?];
    // (an opening beside the lines is no matter, one under a line is: `leg_held`)
    let c = corner_with_openings([p, q], [(on[0].0, on[0].1, n), (on[1].0, on[1].1, m)], &named, size, face, None, false)?;
    if !height_fits(&c, face) {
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
    if !spans.iter().all(|&span| (0..2).all(|i| leg_held(parts[on[i].0], on[i].1, &c, c.toes[i], span))) {
        return None;
    }
    let mut pieces: Vec<Body> = Vec::with_capacity(spans.len());
    for &[from, to] in &spans {
        // (a length as long as the first one is that one moved along)
        let piece = match (pieces.first(), spans.first()) {
            (Some(one), Some(&[a, b])) if ((to - from) - (b - a)).abs() <= 1e-9 => {
                transform(one, Vec3::from(vscale(c.along, from - a)), Vec3::ZERO, Vec3::from(c.along), 0.0).ok()?
            }
            _ => extrude_planar_regions(&c.frame, std::slice::from_ref(&c.region), from, to).ok()?,
        };
        pieces.push(piece);
    }
    solidcraft_kernel::ops::join_pieces(pieces).ok()?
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
            for (part, face, n) in on {
                let across = cross(n, along);
                for (faces, points) in parts[part].1.edge_faces_and_points() {
                    if !faces.contains(&(face as u32)) {
                        continue;
                    }
                    let at: Vec<[f64; 2]> = points.into_iter().map(|p| vsub(arr(p), root)).map(|w| [dot(w, along), dot(w, across)]).collect();
                    if at.iter().all(|p| p[1].abs() <= TOUCH) {
                        edges_along.push(at.iter().fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], p| [lo.min(p[0]), hi.max(p[0])]));
                    }
                }
            }
            // (one edge as long as the joint: the joint is that edge, whatever runs on past it)
            let whole = edges_along.iter().any(|e| (e[0] - lo).abs() <= TOUCH && (e[1] - hi).abs() <= TOUCH);
            let longer = edges_along.iter().find(|e| e[0] <= lo + TOUCH && e[1] >= hi - TOUCH).filter(|_| !one_part && !whole);
            stops = longer.map(|e| FilletNotice::StopsAtPartEnd { joint, length: hi - lo, edge_length: e[1] - e[0] });
            let middle = vadd(root, vscale(along, 0.5 * (lo + hi)));
            let laid = laid_along(bead, &Track::Straight { root, along, way: up, off: 0.0 }, hi - lo).filter(|(_, stopped)| stopped.is_some());
            // (or it stops at an opening past which no stretch had room for the leg, or short of one at the
            // joint's end: told alike, the path going on over them)
            let past = longer.filter(|_| laid.is_none()).and_then(|&ends| {
                let ways = [up, vunit(vsub(n, vscale(m, dot(n, m))))?];
                let runs = straight_runs([parts[on[0].0].1, parts[on[1].0].1], root, along, ways, ends)?;
                let left_out = runs.iter().any(|run| run[0] >= hi || run[1] <= lo) || runs.last()?[1] > hi + BESIDE || runs.first()?[0] < lo - BESIDE;
                left_out.then_some(runs.last()?[1] - runs.first()?[0])
            });
            let (at, stopped) = laid.unwrap_or((middle, past.map(|_| (1, hi - lo))));
            (-dot(n, m), at, past.unwrap_or(hi - lo), stopped)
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
            let length = std::f64::consts::TAU * radius;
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
        ends: [End::Square; 2],
        corner: OutsideCorners::from(OutsideCorner::Wrap),
        family: Family::of_weld(&s.symbol_standard, s.quality.as_deref()),
        level,
        concavity: s.tolerances.get(Deviation::Concavity.key()).copied(),
        second: None,
    };
    let foot = FootJoint { lean, at, bodies: [0, usize::from(!one_part)], faces: [on[0].1, on[1].1] };
    let mut notices = foot_told(&weld, &[foot], joint - 1);
    notices.retain(|n| !matches!(n, FilletNotice::ConcavityPastStandard { .. }));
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
    let chord = vsub(c.toes[1], c.toes[0]);
    let half = 0.5 * dot(chord, chord).sqrt();
    [(c.toes[0], chord), (c.toes[1], vscale(chord, -1.0))].into_iter().all(|(toe, to)| {
        let (Some(back), Some(to)) = (vunit(vscale(toe, -1.0)), vunit(to)) else { return false };
        let angle = dot(back, to).clamp(-1.0, 1.0).det_acos();
        let room = if convex { std::f64::consts::FRAC_PI_2 - angle } else { angle };
        height <= BOUND_SHARE * half * (0.5 * room).det_tan()
    })
}

/// Whether the leg from the corner `c` to `toe` (from its root) lies on face `face` of `body` all
/// along `span`: no edge of the face enters that rectangle, and its middle is on the face. Not
/// sampled along the joint: a notch between two samples would pass.
fn leg_held(body: &Body, face: usize, c: &StraightCorner, toe: [f64; 3], [from, to]: [f64; 2]) -> bool {
    let Some(way) = vunit(toe) else { return false };
    let leg = dot(toe, way);
    // (`Body::edge_faces_and_points` runs its lines this close to a curved edge)
    let chord = (body.size() * 1e-3).max(1e-4);
    let at = |p: Vec3| {
        let w = vsub(arr(p), c.root);
        [dot(w, c.along), dot(w, way)]
    };
    let entered = body.edge_faces_and_points().iter().enumerate().filter(|(_, (faces, _))| faces.contains(&(face as u32))).any(|(e, (_, points))| {
        let grown = if matches!(body.edge_curve_kind(e), EdgeCurveKind::Line) { 0.0 } else { chord };
        // (the leg's end inside the face by a hair: right on its edge the kernel decides)
        let (lo, hi) = ([from + HAIR - grown, HAIR - grown], [to - HAIR + grown, leg + HAIR + grown]);
        points.windows(2).any(|w| enters(at(w[0]), at(w[1]), lo, hi))
    });
    let middle = vadd(c.root, vadd(vscale(c.along, 0.5 * (from + to)), vscale(toe, 0.5)));
    !entered && body.point_lies_on_face(face, middle.into(), TOUCH).ok().flatten().is_some()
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
