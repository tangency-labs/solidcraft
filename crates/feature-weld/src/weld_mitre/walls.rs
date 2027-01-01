//! A butt weld between two hollow ends where the walls lean off them (B33-6): a hopper of one piece on its spout,
//! a duct on its hopper, two hoppers mouth to mouth. Wall by wall the ends meet as two sheets do at a knee
//! ([`super::knee`]), and the bead is the one laid there: its section read across the seam, on the skins outside
//! or in the bore, swept along the wall from corner to corner, or round all of them, mitred at the corners.
//!
//! # Not covered
//!
//! One bead round sharp corners between walls that do not all lean alike: each wall has its own section, and two of them
//! meet in no mitre ([`MitreRefusal::WallsDiffer`]). Round bends between them: [`rounds`].

use cad_values::{Loop2, Plane, Region2, Seg2, Vec2};
use solidcraft_geom::{PlaneGeom as _, Seg2Geom as _};
use solidcraft_kernel::{Body, PathSeg, behind_planes, sweep};

use super::{
    CutEdge, END_IN, MitreFace, MitreRefusal, MitreRun, OBLIQUE, Result, TOUCH, add, arr, cross, cut_edges, dot, grouped, is_straight, knee, length,
    mark_width, mitre_gap, near, normal, out_of, scale, sections_and_height, sub, thickness, touching_mitre, unit,
};
use crate::weld_groove_bent::line_or_arc;

mod rounds;

/// How far to each side of a wall's middle its section is read (mm).
const READ: f64 = 2.0 * END_IN;

/// An edge of a hollow end along which a bead can lie, the other part's wall beside it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct WallEdge {
    /// The edge, the wall's face at it, and its middle.
    pub(crate) edge: usize,
    pub(crate) skin: usize,
    pub(crate) at: [f64; 3],
    /// The other part's edge beside it, and its wall's face there.
    pub(crate) mate: [usize; 2],
    pub(crate) bore: bool,
    /// How far the other part's wall stands out past this edge (mm); below 0 it stands back.
    level: f64,
    /// The thinner of the two walls; `None` on a round between two walls.
    pub(crate) thickness: Option<f64>,
}

impl WallEdge {
    /// Whether it is a flat wall's, not a round's between two.
    pub(crate) fn flat(&self) -> bool {
        self.thickness.is_some()
    }
}

/// Whether face `f` of `body` is the end of a hopper: hollow, and all its walls that lean off it lean the same way.
/// A tube sawn at an angle leans one way at its outside corner and the other at its inside one.
pub(crate) fn hopper_end(body: &Body, f: usize) -> bool {
    normal(body, f).is_some_and(|n| {
        let loops = loops(body, f, n);
        let leans = |way: f64| loops.first().is_some_and(|edges| edges.iter().any(|e| way * e.lean > OBLIQUE));
        loops.len() > 1 && leans(1.0) != leans(-1.0)
    })
}

/// The loops of face `f` of `body`, `n` its normal, the outline first.
fn loops(body: &Body, f: usize, n: [f64; 3]) -> Vec<Vec<CutEdge>> {
    let round = |edges: &Vec<CutEdge>| edges.iter().map(length).sum::<f64>();
    let mut all = grouped(cut_edges(body, f, n));
    all.sort_by(|x, y| round(y).total_cmp(&round(x)));
    all
}

/// Out of the wall `skin` at `at`, along the end face with normal `n`.
fn outward(body: &Body, n: [f64; 3], skin: usize, at: [f64; 3]) -> Option<[f64; 3]> {
    let m = body.face_normal_at(skin, at.into()).ok().flatten().map(arr)?;
    Some(unit(sub(m, scale(n, dot(m, n)))))
}

/// The edges of the hollow end `fa` of `a`, a wall of it leaning, along which a bead can lie between it and the end
/// `fb` of `b`: where a wall of `b` goes on from the wall there, both its faces less than the wall's thickness off
/// (a flush cap has its rim only), one of the leaning walls among them. `None` for any other joint: a hopper on a
/// plate's face is a T, and a box brace runs on into a chord as wide as it is with its upright sides alone, whose
/// groove the box sections' reader fills.
pub(crate) fn wall_edges([(a, fa), (b, fb)]: [(&Body, usize); 2]) -> Option<Vec<WallEdge>> {
    let gap = mitre_gap(a, fa, b, fb)?;
    let n = normal(a, fa)?;
    let (own, other) = (loops(a, fa, n), loops(b, fb, normal(b, fb)?));
    let (outline, bores) = own.split_first()?;
    let back = |body: &Body, f: usize, g: usize| normal(body, f).zip(normal(body, g)).is_some_and(|(m, k)| dot(m, k) < -1.0 + 1e-6);
    // (a bevel leans too, but no face of the bore lies along it)
    let wall = |e: &CutEdge| bores.iter().flatten().any(|o| back(a, e.skin, o.skin));
    if !outline.iter().any(|e| e.lean.abs() > OBLIQUE && wall(e)) {
        return None;
    }
    // (tubes sawn at an angle: a mitre's or a knee's own seams)
    if !hopper_end(a, fa) && (touching_mitre(b, fb, a, fa) || knee(a, fa, b, fb).is_some()) {
        return None;
    }
    let least = own.iter().flatten().filter_map(|e| thickness(a, &[e.skin])).reduce(f64::min)?;
    let mut found: Vec<WallEdge> = Vec::new();
    for (k, edges) in own.iter().enumerate() {
        let bore = k > 0;
        let rims: Vec<&CutEdge> = other.iter().enumerate().filter(|(j, _)| (*j > 0) == bore).flat_map(|(_, edges)| edges).collect();
        for e in edges {
            let (first, last) = (e.pts[0], e.pts[e.pts.len() - 1]);
            let at = if is_straight(&e.pts) { scale(add(first, last), 0.5) } else { e.pts[e.pts.len() / 2] };
            let off = |m: &CutEdge| b.closest_to_point(&[], &[m.edge], at).ok().flatten().map(|c| (c.distance, c.to));
            let nearest = rims.iter().copied().filter_map(|m| Some((off(m)?, m))).min_by(|x, y| x.0.0.total_cmp(&y.0.0));
            let (Some(((_, to), mate)), Some(out)) = (nearest, outward(a, n, e.skin, at)) else { continue };
            let level = dot(sub(to, at), out);
            let past = sub(sub(to, at), add(scale(out, level), scale(n, gap)));
            let own_wall = thickness(a, &[e.skin]);
            // (round a bend the other part's nearest point lies aside, where the two rounds are not one, W629)
            let aside = if own_wall.is_none() && !is_straight(&e.pts) { least } else { TOUCH };
            if dot(past, past).sqrt() <= aside && level.abs() < own_wall.unwrap_or(least) {
                let thickness = own_wall.map(|t| thickness(b, &[mate.skin]).map_or(t, |u| t.min(u)));
                found.push(WallEdge { edge: e.edge, skin: e.skin, at, mate: [mate.edge, mate.skin], bore, level, thickness });
            }
        }
    }
    let through = |w: &WallEdge| {
        !w.flat() || other.len() < 2 || found.iter().any(|o| o.bore != w.bore && back(a, w.skin, o.skin) && back(b, w.mate[1], o.mate[1]))
    };
    let kept: Vec<WallEdge> = found.iter().filter(|w| through(w)).copied().collect();
    let leans = |w: &WallEdge| w.flat() && own.iter().flatten().any(|e| e.edge == w.edge && e.lean.abs() > OBLIQUE);
    kept.iter().any(leans).then_some(kept)
}

/// How far the end `fb` of the second part stands back from the corners between the walls `on` that meet (mm), at most:
/// rounded or cut off there, where the first part's own corners are sharp (a rolled box section under a hopper). 0
/// where its walls run to the corners, and in the bore, into whose corners a round stands out. `all`: every wall of the
/// joint.
pub(crate) fn corner_gap((b, fb): (&Body, usize), on: &[WallEdge], all: &[WallEdge]) -> f64 {
    let Some(n) = normal(b, fb) else { return 0.0 };
    let (walls, corners): (Vec<CutEdge>, Vec<CutEdge>) = cut_edges(b, fb, n).into_iter().partition(|e| all.iter().any(|w| w.mate[0] == e.edge));
    let ends = |e: &CutEdge| [e.pts[0], e.pts[e.pts.len() - 1]];
    let mut widest = 0.0_f64;
    for corner in grouped(corners) {
        let meets = |wall: &CutEdge| corner.iter().any(|e| ends(e).iter().any(|&p| ends(wall).iter().any(|&q| near(p, q))));
        // a point of each straight wall beside the corner, and out of it
        let beside: Vec<([f64; 3], [f64; 3])> = walls
            .iter()
            .filter(|wall| on.iter().any(|w| w.mate[0] == wall.edge) && is_straight(&wall.pts) && meets(wall))
            .filter_map(|wall| {
                let [p, q] = ends(wall);
                let at = scale(add(p, q), 0.5);
                Some((at, outward(b, n, wall.skin, at)?))
            })
            .collect();
        if beside.len() < 2 {
            continue;
        }
        for e in &corner {
            // (a corner cut off straight has its two ends for points: its middle too)
            let middle = solidcraft_kernel::edge_middle(b, e.edge).ok().flatten().map(arr);
            for p in e.pts.iter().copied().chain(middle) {
                widest = widest.max(beside.iter().map(|&(at, out)| dot(sub(at, p), out)).fold(f64::INFINITY, f64::min));
            }
        }
    }
    widest
}

/// The beads on the seam along the walls `on` of [`wall_edges`], one for each run of them that meet at corners, and
/// what [`super::mitre_weld`] tells of its bead.
///
/// # Errors
/// [`MitreRefusal::WallsDiffer`] where the walls of a run give different sections; else as `mitre_weld`.
pub(crate) fn walls_weld(picks: [(&Body, usize); 2], face: MitreFace, on: &[WallEdge]) -> Result<(Vec<Body>, MitreRun)> {
    let swept = runs(picks[0].0, on).and_then(|runs| runs.into_iter().map(|run| laid(picks, face, run)).collect::<Result<Vec<_>>>());
    let made = match swept {
        Err(MitreRefusal::WallsDiffer) => {
            // (the mark one width all along here too)
            let thinnest = on.iter().filter_map(|w| w.thickness).reduce(f64::min).map(mark_width);
            let face = if face == (MitreFace::Mark { w: None }) { MitreFace::Mark { w: thinnest } } else { face };
            vec![rounds::laid(picks, face, on).map_err(|_| MitreRefusal::WallsDiffer)?]
        }
        made => made?,
    };
    let told = MitreRun {
        ring: made.iter().all(|(_, told)| told.ring),
        lower: made.iter().find_map(|(_, told)| told.lower),
        uncut: made.iter().find_map(|(_, told)| told.uncut),
        apart: false,
        run: if let [(_, told)] = made.as_slice() { told.run } else { None },
    };
    Ok((made.into_iter().map(|(body, _)| body).collect(), told))
}

/// `on` in runs of edges of `a` that meet end to end, each edge as its line or arc running on from the one before.
fn runs(a: &Body, on: &[WallEdge]) -> Result<Vec<Vec<(WallEdge, PathSeg)>>> {
    let edges = a.edge_faces_and_points();
    // (a loft's straight edge may be held as a spline)
    let course = |edge: usize| -> Option<PathSeg> {
        let pts: Vec<[f64; 3]> = edges.get(edge)?.1.iter().map(|&p| arr(p)).collect();
        if is_straight(&pts) { Some(PathSeg::Line { a: (*pts.first()?).into(), b: (*pts.last()?).into() }) } else { line_or_arc(a, edge).ok() }
    };
    let mut left = on.iter().map(|w| Some((*w, course(w.edge)?))).collect::<Option<Vec<_>>>().ok_or(MitreRefusal::WallsDiffer)?;
    let meets = |left: &[(WallEdge, PathSeg)], p: [f64; 3]| left.iter().position(|(_, s)| near(arr(s.start()), p) || near(arr(s.end()), p));
    let mut runs = Vec::new();
    while let Some(first) = left.pop() {
        let mut run = vec![first];
        loop {
            let (from, to) = (arr(run[0].1.start()), arr(run[run.len() - 1].1.end()));
            if run.len() > 1 && near(from, to) {
                break;
            }
            if let Some(i) = meets(&left, to) {
                let (w, s) = left.swap_remove(i);
                run.push((w, if near(arr(s.start()), to) { s } else { s.reversed() }));
            } else if let Some(i) = meets(&left, from) {
                let (w, s) = left.swap_remove(i);
                run.insert(0, (w, if near(arr(s.end()), from) { s } else { s.reversed() }));
            } else {
                break;
            }
        }
        runs.push(run);
    }
    Ok(runs)
}

/// The line along the flat wall `w` that the height of its bead's face is measured from ([`across`]), in the middle of a
/// gap, and the unit way out between the two walls' faces. `None` round a bend.
pub(crate) fn wall_seam([(a, fa), (b, fb)]: [(&Body, usize); 2], w: &WallEdge) -> Option<([[f64; 3]; 2], [f64; 3])> {
    let n = normal(a, fa)?;
    let off = add(scale(outward(a, n, w.skin, w.at)?, w.level.max(0.0)), scale(n, mitre_gap(a, fa, b, fb)? / 2.0));
    let edges = a.edge_faces_and_points();
    let pts: Vec<[f64; 3]> = edges.get(w.edge)?.1.iter().map(|&p| arr(p)).collect();
    if !w.flat() || !is_straight(&pts) {
        return None;
    }
    let run = [add(*pts.first()?, off), add(*pts.last()?, off)];
    Some((run, unit(add(normal(a, w.skin)?, normal(b, w.mate[1])?))))
}

/// The section across the seam in the middle of a wall: `x` into the first part, `y` out of the wall, the origin
/// on the first part's edge; which way the seam runs there, and how high the crest stands over the toes.
struct Across {
    x: [f64; 3],
    y: [f64; 3],
    segs: Vec<Seg2>,
    way: [f64; 3],
    height: f64,
}

/// [`Across`] the wall `w`, its edge running along `seg`.
fn across(picks: [(&Body, usize); 2], face: MitreFace, w: &WallEdge, seg: &PathSeg) -> Result<Across> {
    let (a, fa) = picks[0];
    let (at, way) = seg.along(0.5).map(|(p, t)| (arr(p), arr(t))).ok_or(MitreRefusal::SeamNotOneRun)?;
    let out = normal(a, fa).and_then(|n| outward(a, n, w.skin, at)).ok_or(MitreRefusal::NotMitre)?;
    // (from the wall that stands out further: the step from there down to the other one is filled)
    let from = add(at, scale(out, w.level.max(0.0)));
    let middle = vec![vec![sub(from, scale(way, READ)), add(from, scale(way, READ))]];
    let (sections, _, height) = sections_and_height(picks, face, &middle, &[w.skin], false)?;
    let (plane, region) = sections.into_iter().next().ok_or(MitreRefusal::SeamNotOneRun)?;
    let (x, y) = (arr(plane.x), arr(plane.y));
    let off = sub(arr(plane.origin), at);
    let segs = crate::weld_float::moved(&region.outer.segs, Vec2::new(dot(off, x), dot(off, y)));
    Ok(Across { x, y, segs, way, height })
}

/// Whether two sections are one.
fn alike(p: &[Seg2], q: &[Seg2]) -> bool {
    let same = |s: &Seg2, t: &Seg2| [0.0, 0.5, 1.0].iter().all(|&k| crate::weld_groove::near(s.point_at(k), t.point_at(k), TOUCH));
    p.len() == q.len() && p.iter().zip(q).all(|(s, t)| same(s, t))
}

/// The bead along one run of walls.
fn laid(picks: [(&Body, usize); 2], face: MitreFace, mut run: Vec<(WallEdge, PathSeg)>) -> Result<(Body, MitreRun)> {
    let closed = run.len() > 1 && near(arr(run[0].1.start()), arr(run[run.len() - 1].1.end()));
    // (the mark one width all along: the thinnest wall's)
    let face = match face {
        MitreFace::Mark { w: None } => MitreFace::Mark { w: run.iter().filter_map(|(w, _)| w.thickness).reduce(f64::min).map(mark_width) },
        face => face,
    };
    // (a closed run from the middle of a side, not from a corner's mitre)
    if closed && let Some(k) = run.iter().position(|(_, seg)| matches!(seg, PathSeg::Line { .. })) {
        run.rotate_left(k);
        if let (w, PathSeg::Line { a, b }) = run[0] {
            let middle = scale(add(arr(a), arr(b)), 0.5).into();
            run[0].1 = PathSeg::Line { a: middle, b };
            run.push((w, PathSeg::Line { a, b: middle }));
        }
    }
    let mut read = run.iter().map(|(w, seg)| across(picks, face, w, seg)).collect::<Result<Vec<_>>>()?;
    if read.iter().any(|one| !alike(&one.segs, &read[0].segs)) {
        return Err(MitreRefusal::WallsDiffer);
    }
    // (the sweep starts where x × y runs along the path)
    if dot(cross(read[0].x, read[0].y), read[0].way) < 0.0 {
        run = run.into_iter().rev().map(|(w, seg)| (w, seg.reversed())).collect();
        read.reverse();
    }
    let height = read.iter().map(|one| one.height).fold(f64::INFINITY, f64::min);
    let first = read.swap_remove(0);
    let ends = if closed { None } else { Some(drawn_in(picks[1], &mut run)) };
    let path: Vec<PathSeg> = run.iter().map(|(_, seg)| *seg).collect();
    let plane = Plane { origin: path[0].start(), x: first.x.into(), y: first.y.into() };
    let mut body = sweep(&plane, &Region2 { outer: Loop2 { segs: first.segs }, holes: Vec::new() }, &path)?;
    if !closed && !run[0].0.bore {
        let beyond = narrowing(picks, &run);
        // (a cut refused: its end stands square past the wall's edge)
        if !beyond.is_empty()
            && let Ok((Some(cut), _)) = behind_planes(&body, &beyond)
        {
            body = cut;
        }
    }
    let (body, uncut) = out_of(&body, picks)?;
    let lower = match face {
        MitreFace::Convex { h, .. } | MitreFace::Blended { h, .. } if height < h - TOUCH => Some([h, height]),
        _ => None,
    };
    let straight = matches!(path.as_slice(), [PathSeg::Line { .. }]);
    Ok((body, MitreRun { ring: closed, lower, uncut, run: ends.filter(|_| straight), apart: false }))
}

/// Where the open `run` starts and ends, no farther than the second part's walls beside it go; its lines are drawn
/// in to there, and [`END_IN`] more, off the parts' own faces.
fn drawn_in((b, fb): (&Body, usize), run: &mut [(WallEdge, PathSeg)]) -> [[f64; 3]; 2] {
    let rim = normal(b, fb).map(|m| cut_edges(b, fb, m)).unwrap_or_default();
    let last = run.len() - 1;
    let mut ends = [arr(run[0].1.start()), arr(run[last].1.end())];
    for (k, end) in [(0, 0), (last, 1)] {
        let (w, seg) = run[k];
        let (PathSeg::Line { a, b }, Some(mate)) = (seg, rim.iter().find(|e| e.edge == w.mate[0])) else { continue };
        let way = unit(sub(arr(b), arr(a)));
        let far = |p: [f64; 3]| dot(sub(p, arr(a)), way);
        let (p, q) = (far(mate.pts[0]), far(mate.pts[mate.pts.len() - 1]));
        let on = |s: f64| add(arr(a), scale(way, s));
        run[k].1 = if end == 0 {
            let from = p.min(q).max(0.0);
            ends[0] = on(from);
            PathSeg::Line { a: on(from + END_IN).into(), b }
        } else {
            let to = p.max(q).min(far(arr(b)));
            ends[1] = on(to);
            PathSeg::Line { a, b: on(to - END_IN).into() }
        };
    }
    ends
}

/// The planes of the walls beside an open `run` of outside walls that lean in from the end, on either part: past
/// them the run's own walls have ended, and the bead lay over nothing.
fn narrowing([(a, fa), (b, fb)]: [(&Body, usize); 2], run: &[(WallEdge, PathSeg)]) -> Vec<Plane> {
    let beside = |body: &Body, f: usize, own: &[usize]| -> Vec<Plane> {
        let edges = normal(body, f).map(|n| cut_edges(body, f, n)).unwrap_or_default();
        let ends = |e: &CutEdge| [e.pts[0], e.pts[e.pts.len() - 1]];
        let meets =
            |e: &CutEdge| edges.iter().filter(|o| own.contains(&o.edge)).any(|o| ends(o).iter().any(|&p| ends(e).iter().any(|&q| near(p, q))));
        let leaning = edges.iter().filter(|e| e.lean < -OBLIQUE && !own.contains(&e.edge) && meets(e));
        leaning.filter_map(|e| Plane::from_normal(body.planar_face(e.skin)?.origin, normal(body, e.skin)?)).collect()
    };
    let own = |of: &dyn Fn(&WallEdge) -> usize| run.iter().map(|(w, _)| of(w)).collect::<Vec<usize>>();
    [beside(a, fa, &own(&|w| w.edge)), beside(b, fb, &own(&|w| w.mate[0]))].concat()
}
