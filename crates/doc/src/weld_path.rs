//! Floating welds (T79) on the model: their sketch path read from a state, which the weld crate
//! does not see, and handed to its builder; and Tangent Chain on a sketch's 3D curves, which
//! follows them as that path does.
use cad_geom::det::DetMath;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::Vec3;

use crate::ModelState;
use crate::eval::SolvedSketch;
use crate::weld::{WeldPath, WeldPick, WeldSettings};
use crate::weld_build::{BuiltWeld, WeldBuildRefusal};
use crate::weld_float::FloatPath;
use crate::weld_follow::{on_sketches, point_of};
use crate::weld_symbol_place::Tie;

/// What a floating weld follows on `state`: its sketch curves chained and its contours' outlines,
/// with the sketch's normal, the weld's up (Q19). `None` for a weld picked on parts.
pub fn float_path(s: &WeldSettings, state: &ModelState) -> Option<Result<FloatPath, WeldBuildRefusal>> {
    let s = &*on_sketches(s, state);
    let path = s.path.as_ref()?;
    let chained = state.sketch(path.sketch).filter(|_| s.tangent_chain).map(|solved| chained_path(path, &solved.sketch));
    let found = crate::eval::weld_path(state, chained.as_ref().unwrap_or(path)).map_err(|e| WeldBuildRefusal::Path(e.to_string()));
    Some(found.and_then(|found| if path.names_nothing() { through_points(s, state, found) } else { Ok(found) }))
}

/// Whether every path the floating weld `s` follows on `state` ends where it starts: with no ends, it is all around
/// (ISO 2553:2019 4.5.2). False for a weld picked on parts, or a path that is not found.
pub fn float_closes(s: &WeldSettings, state: &ModelState) -> bool {
    let Some(Ok(path)) = float_path(s, state) else { return false };
    let closes =
        |one: &Vec<solidcraft_kernel::PathSeg>| crate::weld_float::exact_path(one).and_then(|one| crate::weld_float::closes(&one)).unwrap_or(false);
    !path.paths.is_empty() && path.paths.iter().all(closes)
}

/// The plane a tack at `p` stands on: that of `on`, the sketch of its weld, where `p` lies on it or is one of its 3D curves',
/// else that of another sketch that has a point there.
fn plane_under<'a>(on: &'a SolvedSketch, state: &'a ModelState, p: Vec3) -> Option<&'a SolvedSketch> {
    if on.plane.height(p).abs() <= crate::weld_build::TOUCH || point_of(on, p).is_some() {
        return Some(on);
    }
    state.sketches.iter().find(|ss| point_of(ss, p).is_some()).map(|ss| &**ss)
}

/// The tacks `s` at points of sketches in several planes, each point's by its place, by the way up from its plane; one way
/// alone gives nothing.
fn by_planes(s: &WeldSettings, state: &ModelState) -> Vec<([f64; 3], Vec<usize>)> {
    let Some(on) = s.path.as_ref().and_then(|path| state.sketch(path.sketch)) else { return Vec::new() };
    let mut groups: Vec<([f64; 3], Vec<usize>)> = Vec::new();
    for (i, pick) in s.picks.get("point").into_iter().flatten().enumerate() {
        let Some(under) = pick.point.and_then(|p| plane_under(on, state, p.into())) else { return Vec::new() };
        let up: [f64; 3] = under.plane.normal().into();
        match groups.iter_mut().find(|(way, _)| solidcraft_feature_weld::edge_place::same_place(*way, up)) {
            Some((_, own)) => own.push(i),
            None => groups.push((up, vec![i])),
        }
    }
    if groups.len() > 1 { groups } else { Vec::new() }
}

/// `found` with the paths of tacks at points of a sketch, no curve picked (W89): a line of its own
/// through each point, a tack long along the x axis of the sketch it is on. A point on no sketch
/// (of one deleted since) is refused.
fn through_points(s: &WeldSettings, state: &ModelState, mut found: FloatPath) -> Result<FloatPath, WeldBuildRefusal> {
    let on = s.path.as_ref().and_then(|path| state.sketch(path.sketch));
    let (Some(on), Some(&length)) = (on, s.size.get("l")) else { return Ok(found) };
    for p in s.picks.get("point").into_iter().flatten().filter_map(|pick| pick.point) {
        let p = Vec3::new(p[0], p[1], p[2]);
        let Some(under) = plane_under(on, state, p) else {
            return Err(WeldBuildRefusal::Picks("a point of these tacks is no sketch's point any more: click it again"));
        };
        let half = under.plane.x * (length / 2.0);
        found.paths.push(vec![solidcraft_kernel::PathSeg::Line { a: p - half, b: p + half }]);
    }
    Ok(found)
}

/// `path` with Tangent Chain on (FP06, FP30): each curve it names brings every curve of `sketch`
/// that carries it on smoothly, as the Weld panel adds them while picking; read afresh at each
/// build, so the weld follows the chain as the sketch changes. Each curve is taken once.
pub fn chained_path(path: &WeldPath, sketch: &solidcraft_sketch::Sketch) -> WeldPath {
    let tolerance = solidcraft_geom::TANGENT_CHAIN;
    let mut curves: Vec<String> = Vec::new();
    for id in &path.curves {
        let chain = match sketch.curve_index(id) {
            Some(start) => sketch.tangent_chain(start, tolerance).into_iter().filter_map(|c| sketch.curves.get(c)).map(|c| c.id.clone()).collect(),
            None => wire_tangent_chain(sketch, id, tolerance),
        };
        for id in chain {
            if !curves.contains(&id) {
                curves.push(id);
            }
        }
    }
    WeldPath { curves, ..path.clone() }
}

/// A pick of a floating weld's path: a curve of its sketch by its id, or a closed contour by its
/// place among the sketch's profiles, as the view picks it.
#[derive(Clone, Debug, PartialEq)]
pub enum PathPick {
    Curve(String),
    Contour(usize),
}

/// The welds sketch picks make (B27-U5; AlexanderMech, 19 Dec: one weld and symbol per connected run), each
/// pick with its sketch: the picks' indices, in pick order. Two picks of one sketch are one run
/// where their curves meet: end to end, an end on the middle of another, or crossing.
///
/// shortcut: a 3D curve meets another at their ends only; compare them along their length when a
/// 3D sketch with a T turns up.
pub fn connected_runs(state: &ModelState, picks: &[(u64, PathPick)]) -> Vec<Vec<usize>> {
    let drawn: Vec<Drawn> = picks.iter().map(|(sketch, pick)| Drawn::of(state, *sketch, pick)).collect();
    let mut runs: Vec<Vec<usize>> = Vec::new();
    for (i, own) in drawn.iter().enumerate() {
        let (met, apart): (Vec<_>, Vec<_>) =
            runs.into_iter().partition(|run: &Vec<usize>| run.iter().filter_map(|&j| drawn.get(j)).any(|other| own.meets(other)));
        runs = apart;
        runs.push(met.into_iter().flatten().chain([i]).collect());
    }
    for run in &mut runs {
        run.sort_unstable();
    }
    runs.sort_unstable();
    runs
}

/// A pick of a path as [`connected_runs`] compares it: where its curve ends (none for a contour)
/// and its pieces in the sketch's plane (none for a 3D curve).
struct Drawn {
    sketch: u64,
    ends: Option<[Vec3; 2]>,
    flat: Vec<cad_values::Seg2>,
}

impl Drawn {
    fn of(state: &ModelState, sketch: u64, pick: &PathPick) -> Self {
        let solved = state.sketch(sketch);
        let (ends, flat) = match pick {
            PathPick::Contour(index) => (None, solved.and_then(|ss| ss.profiles.get(*index)).map(|p| p.region.outer.segs.clone())),
            PathPick::Curve(id) => {
                (solved.and_then(|ss| curve_ends(ss, id)), solved.and_then(|ss| ss.sketch.curve_index(id).map(|curve| ss.sketch.segs(curve))))
            }
        };
        Self { sketch, ends, flat: flat.unwrap_or_default() }
    }

    fn meets(&self, other: &Self) -> bool {
        let touch = crate::weld_build::TOUCH;
        let end_to_end = |p: &Vec3| other.ends.iter().flatten().any(|q| p.dist(*q) <= touch);
        self.sketch == other.sketch
            && (self.ends.iter().flatten().any(end_to_end) || self.flat.iter().any(|a| other.flat.iter().any(|b| pieces_meet(a, b, touch))))
    }
}

/// Whether two pieces of one sketch meet: an end of one on the other, or the two crossing.
fn pieces_meet(a: &cad_values::Seg2, b: &cad_values::Seg2, touch: f64) -> bool {
    use solidcraft_kernel::affine::{segment_crossings, segment_distance};
    let on = |seg: &cad_values::Seg2, p: cad_values::Vec2| segment_distance(seg, p).is_some_and(|d| d <= touch);
    // (they cross as the whole lines or circles they lie on: only a point on both pieces counts)
    [a.start(), a.end()].into_iter().any(|p| on(b, p))
        || [b.start(), b.end()].into_iter().any(|p| on(a, p))
        || segment_crossings(a, b).into_iter().any(|p| on(a, p) && on(b, p))
}

/// Where curve `id` of a sketch, flat or 3D, starts and ends, as a path takes it. None for a curve
/// that is not there.
fn curve_ends(ss: &crate::eval::SolvedSketch, id: &str) -> Option<[Vec3; 2]> {
    if let Some(curve) = ss.sketch.curve_index(id) {
        let segs = ss.sketch.exact_segs(curve).unwrap_or_else(|| ss.sketch.segs(curve));
        return Some([ss.plane.to_world(segs.first()?.start()), ss.plane.to_world(segs.last()?.end())]);
    }
    let wire = ss.sketch.wires.iter().find(|w| w.id == id)?;
    let points = solidcraft_kernel::piece_points(&crate::eval::wire_piece(wire).ok()?);
    Some([*points.first()?, *points.last()?])
}

/// The curves `ids` of a sketch as chains that each run end to end, for a path that is not one
/// chain (B27-U5): lines apart from each other, a closed outline and the circle in it, three lines
/// from one point. Each chain in the order it runs, from its end picked first. All of them as one
/// chain where a curve is not there, for the path's own refusal to name it.
pub(crate) fn end_to_end(ss: &crate::eval::SolvedSketch, ids: &[String]) -> Vec<Vec<String>> {
    /// An end of a curve, and whether the curve is flat.
    type CurveEnd = (Vec3, bool);
    // as near as the path's own chaining asks: 3D curves may be linked, and only that close
    let meets = |p: CurveEnd, q: CurveEnd| p.0.dist(q.0) <= if p.1 && q.1 { 1e-5 } else { 1e-3 };
    let mut rest: Vec<(usize, [CurveEnd; 2])> = Vec::with_capacity(ids.len());
    for (i, id) in ids.iter().enumerate() {
        let Some(ends) = curve_ends(ss, id) else { return vec![ids.to_vec()] };
        let flat = ss.sketch.curve_index(id).is_some();
        rest.push((i, ends.map(|p| (p, flat))));
    }
    let mut chains = Vec::new();
    while !rest.is_empty() {
        let (first, [mut start, mut end]) = rest.remove(0);
        let mut chain = vec![first];
        while !meets(start, end) {
            let next = |at: CurveEnd| rest.iter().position(|(_, [a, b])| !meets(*a, *b) && (meets(*a, at) || meets(*b, at)));
            let (found, on) = match (next(end), next(start)) {
                (Some(found), _) => (found, true),
                (None, Some(found)) => (found, false),
                (None, None) => break,
            };
            let (curve, [a, b]) = rest.remove(found);
            if on {
                end = if meets(a, end) { b } else { a };
                chain.push(curve);
            } else {
                start = if meets(a, start) { b } else { a };
                chain.insert(0, curve);
            }
        }
        if chain.last() < chain.first() {
            chain.reverse();
        }
        chains.push(chain.into_iter().filter_map(|i| ids.get(i).cloned()).collect());
    }
    chains
}

/// Tangent Chain on a weld picked on parts (FO44): each edge picked brings every edge of its part
/// that runs on from it smoothly ([`crate::ModelBody::curve_chain`]; a fillet's [`fillet_chain`]), added to its pick group by
/// part, index and middle, as the Weld panel adds them while picking. An edge already picked is
/// not added again, so the panel's own list comes back as it is. A fillet's faces are swapped for
/// the foot edge they name first, where that edge runs on ([`crate::weld_build::chain_face_picks`]).
pub fn chain_edge_picks(s: &mut WeldSettings, state: &ModelState) {
    if !s.tangent_chain {
        return;
    }
    let parts: Vec<(&str, &solidcraft_kernel::Body)> = state.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    crate::weld_build::chain_face_picks(s, &parts);
    let fillet = s.weld_type == "fillet";
    for picks in s.picks.values_mut() {
        let mut more: Vec<WeldPick> = Vec::new();
        for pick in picks.iter().filter(|p| p.edge.is_some()) {
            let (Some(name), Some(index)) = (&pick.body, pick.index) else { continue };
            let Some(body) = state.body(name).filter(|b| !b.body.is_mesh()) else { continue };
            let chain = if fillet { fillet_chain(state, name, index) } else { body.curve_chain(index).into_iter().map(|i| (i, None)).collect() };
            for (i, open) in chain.into_iter().skip(1) {
                let taken = |p: &WeldPick| p.body.as_ref() == Some(name) && p.index == Some(i);
                if picks.iter().chain(&more).any(taken) {
                    continue;
                }
                let middle = || solidcraft_kernel::edge_middle(&body.body, i).ok().flatten().map(|mid| [mid.x, mid.y, mid.z]);
                let Some(at) = open.or_else(middle) else { continue };
                more.push(WeldPick {
                    point: None,
                    edge: Some(at),
                    face: None,
                    body: Some(name.clone()),
                    index: Some(i),
                    name: None,
                    from_edges: None,
                    source: None,
                });
            }
        }
        picks.extend(more);
    }
}

/// The edges Tangent Chain brings a fillet with edge `index` of part `name`, that one first: the edges it runs on into that
/// lie on a joint and are not wholly under another part, each with a place on it open to a bead
/// ([`crate::weld_build::open_edges`]). For the Weld panel's picks and a command's alike.
pub fn fillet_chain(state: &ModelState, name: &str, index: usize) -> Vec<(usize, Option<[f64; 3]>)> {
    let chain = state.body(name).map_or_else(|| vec![index], |body| body.curve_chain(index));
    let parts: Vec<(&str, &solidcraft_kernel::Body)> = state.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    let own = parts.iter().position(|(part, _)| *part == name).unwrap_or(parts.len());
    crate::weld_build::open_edges(chain, own, &parts)
}

/// A seam clicked at the two ends of a run of sketch curves (SE16, AlexanderMech 18 Dec): the seam
/// follows those curves, as one picked as its path does, its clicks kept to name the sheet. Each
/// click within [`ON_CURVE_END`] of a curve's end; the curves met end to end from one click to the
/// other, each drawn (not construction) curve of one sketch once. Left as it is for any other
/// weld, or where no sketch runs so.
///
/// shortcut: where several curves go on from one end, the first drawn is followed; search the
/// branches if a guide sketch with forks turns up.
pub fn seam_clicks_on_sketch(s: &mut WeldSettings, state: &ModelState) {
    if s.weld_type != "seam" || s.path.is_some() {
        return;
    }
    let Some(line) = s.picks.get("line") else { return };
    let clicks: Vec<Vec3> = line.iter().filter_map(|p| p.face.or(p.point)).map(|q| Vec3::new(q[0], q[1], q[2])).collect();
    let [from, to] = clicks[..] else { return };
    for ss in &state.sketches {
        // each drawn curve's ends in the world
        let ends: Vec<(String, Vec3, Vec3)> = ss
            .sketch
            .curves
            .iter()
            .enumerate()
            .filter(|(_, c)| !c.construction)
            .filter_map(|(ci, c)| {
                let segs = ss.sketch.segs(ci);
                Some((c.id.clone(), ss.plane.to_world(segs.first()?.start()), ss.plane.to_world(segs.last()?.end())))
            })
            .collect();
        let mut chain: Vec<String> = Vec::new();
        let (mut at, mut reach) = (from, ON_CURVE_END);
        while let Some((id, a, b)) = ends.iter().find(|(id, a, b)| !chain.contains(id) && (a.dist(at) <= reach || b.dist(at) <= reach)) {
            chain.push(id.clone());
            at = if a.dist(at) <= reach { *b } else { *a };
            // curves drawn end to end share their ends
            reach = 1e-6;
            if at.dist(to) <= ON_CURVE_END {
                s.path = Some(WeldPath { sketch: ss.feature, curves: chain, contours: Vec::new() });
                return;
            }
        }
    }
}

/// How near a click lies to a sketch curve's end to be on it (mm, [`seam_clicks_on_sketch`]).
const ON_CURVE_END: f64 = 0.5;

/// Whether the floating weld `s` has the same path on `was` as on `now`, so beads built on `was`
/// still hold: its parts are none, so a sketch edit changes only this. True for a weld picked on
/// parts, where the planes it runs from and to (W32) are where they were.
pub fn same_float_path(s: &WeldSettings, was: &ModelState, now: &ModelState) -> bool {
    // (nor has a point it was put at moved in its sketch, on parts or not: W89)
    if on_sketches(s, was).picks != on_sketches(s, now).picks {
        return false;
    }
    crate::weld_follow::same_planes(s, was, now) && (s.path.is_none() || float_path(s, was).map(Result::ok) == float_path(s, now).map(Result::ok))
}

/// Builds the floating weld `s` along its sketch path on `state`
/// ([`crate::weld_build::build_floating`]); a surfacing layer on part of a face on that face, found again by its name.
///
/// # Errors
/// [`WeldBuildRefusal::Picks`] for a weld with no path, [`WeldBuildRefusal::Path`] for a path or such a face not
/// in the model, and the builder's.
pub fn build_floating(s: &WeldSettings, state: &ModelState) -> Result<BuiltWeld, WeldBuildRefusal> {
    // between limits: measured along the path, then laid with the From/To they give (W32)
    if s.limits.is_some() {
        let parts: Vec<(&str, &solidcraft_kernel::Body)> = state.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
        let build = |now: &mut WeldSettings| crate::weld_build::floating_between_limits(now, &parts, |one| build_floating(one, state));
        return crate::weld_follow::with_limits(&mut s.clone(), state, build);
    }
    let s = &*on_sketches(s, state);
    let path = float_path(s, state).ok_or(WeldBuildRefusal::Picks("a floating weld needs a path"))??;
    // a seam along a sketch curve on the top sheet (SE16): on the parts it lies on
    if s.weld_type == "seam" {
        let parts: Vec<(&str, &solidcraft_kernel::Body)> = state.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
        let segs = path.paths.first().ok_or(WeldBuildRefusal::Picks("a seam weld along a sketch needs a curve"))?;
        if path.paths.len() > 1 {
            return Err(WeldBuildRefusal::Picks("a seam weld follows one line of curves that meet: make a weld along each"));
        }
        return crate::weld_build::seam_along(s, &parts, segs);
    }
    if s.layer_within() {
        use crate::weld_follow::WeldStatus;
        let parts: Vec<&crate::ModelBody> = state.bodies.iter().collect();
        let now = crate::weld_follow::follow_picks(s, &parts).map_err(|status| match status {
            WeldStatus::Lost(why) | WeldStatus::Failed(why) | WeldStatus::Suppressed(why) => WeldBuildRefusal::Path(why),
            WeldStatus::NoLongerFits { why, .. } | WeldStatus::Ambiguous { why, .. } => WeldBuildRefusal::Path(why),
            WeldStatus::Built => WeldBuildRefusal::Picks("the face of the layer is not found: pick it again"),
        })?;
        let parts: Vec<(&str, &solidcraft_kernel::Body)> = state.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
        return crate::weld_build::surfaced_within(&now, &parts, &path.regions);
    }
    // tacks at points of sketches in several planes: those of each plane stand up from it
    let planes = if s.path.as_ref().is_some_and(WeldPath::names_nothing) { by_planes(s, state) } else { Vec::new() };
    if !planes.is_empty() {
        let mut built = BuiltWeld { bodies: Vec::new(), notices: Vec::new() };
        for (up, own) in planes {
            let mut one = s.clone();
            if let Some(points) = one.picks.get_mut("point") {
                *points = own.iter().filter_map(|&i| points.get(i).cloned()).collect();
            }
            let paths = own.iter().filter_map(|&i| path.paths.get(i).cloned()).collect();
            let some = crate::weld_build::build_floating(&one, FloatPath { paths, regions: Vec::new(), up })?;
            built.bodies.extend(some.bodies);
            built.notices.extend(some.notices.into_iter().filter(|told| !built.notices.contains(told)).collect::<Vec<_>>());
        }
        return Ok(built);
    }
    crate::weld_build::build_floating(s, path)
}

/// Where a floating weld's symbol is drawn on `state` ([`crate::weld_symbol_place::float_tie`]).
/// None for a weld picked on parts, or a path that is not there.
pub fn float_tie(settings: &WeldSettings, state: &ModelState) -> Option<Tie> {
    crate::weld_symbol_place::float_tie(&on_sketches(settings, state), &float_path(settings, state)?.ok()?)
}

/// Tangent Chain on a sketch's 3D curves: curve `start` with every 3D curve that carries it on
/// smoothly, in both directions, as [`solidcraft_sketch::Sketch::tangent_chain`] follows the flat
/// ones: each ends where the one before does (to 1e-6), turning no more than `tolerance` radians
/// there, and the chain stops where two curves both carry it on. `start` comes first; a closed or
/// unknown curve is a chain of its own.
pub fn wire_tangent_chain(sketch: &solidcraft_sketch::Sketch, start: &str, tolerance: f64) -> Vec<String> {
    const MEETS: f64 = 1e-6;
    /// Where a curve ends, and the way out past it.
    type WireEnd = (Vec3, Vec3);
    let ends = |wire: &solidcraft_sketch::Wire| -> Option<[WireEnd; 2]> {
        let piece = crate::eval::wire_piece(wire).ok()?;
        let segs = solidcraft_kernel::path_segs(&solidcraft_kernel::PointPath { pieces: vec![piece] }).ok()?;
        let (first, last) = (segs.first()?, segs.last()?);
        Some([(first.start(), -first.tangents()?.0), (last.end(), last.tangents()?.1)])
    };
    let mut chain = vec![start.to_string()];
    let Some(wire) = sketch.wires.iter().find(|w| w.id == start) else { return chain };
    let Some(own) = ends(wire).filter(|[a, b]| a.0.dist(b.0) > MEETS) else { return chain };
    // (a world curve and one that follows its component do not share coordinates)
    let others: Vec<(&str, [WireEnd; 2])> = sketch
        .wires
        .iter()
        .filter(|w| w.id != start && w.space == wire.space && w.construction == wire.construction)
        .filter_map(|w| Some((w.id.as_str(), ends(w)?)))
        .collect();
    // two unit ways out that run on into each other add to no more than this
    let straight = 2.0 * (tolerance / 2.0).det_sin();
    for mut end in own {
        loop {
            let carries_on = |(id, [a, b]): &(&str, [WireEnd; 2])| {
                let on = |p: &WireEnd| p.0.dist(end.0) <= MEETS && p.1.dist(-end.1) <= straight;
                let far = if on(a) { b } else { on(b).then_some(a)? };
                (!chain.iter().any(|c| c == id)).then(|| (id.to_string(), *far))
            };
            let next: Vec<(String, WireEnd)> = others.iter().filter_map(carries_on).collect();
            let [(id, far)] = &next[..] else { break };
            chain.push(id.clone());
            end = *far;
        }
    }
    chain
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use solidcraft_kernel::PathSeg;

    /// A sketch's 3D curves, drawn end to end: a line, an arc that leaves it tangent in a plane
    /// across the sketch's, a spline and a control point spline. A weld's path takes them as the arc
    /// and the splines they are, not their chords; Tangent Chain from the line or the arc takes both
    /// and stops at the corner after them.
    #[test]
    fn a_sketch_s_3d_curves_are_followed_as_drawn_and_chained() {
        use solidcraft_sketch::WireSpace::World;
        let v = Vec3::new;
        let mut sketch = solidcraft_sketch::Sketch::new();
        let way = v(0.0, 0.6, 0.8);
        let side = 50.0 * 0.5f64.sqrt();
        let start = v(40.0, 0.0, 0.0);
        // a quarter circle of radius 50 from the line's end along x toward `way`
        let end = start + v(50.0, 0.0, 0.0) + way * 50.0;
        let through = start + v(side, 0.0, 0.0) + way * (50.0 - side);
        let line = sketch.add_drawn_wire_in(&[v(0.0, 0.0, 0.0), start], World).unwrap();
        let arc = sketch.add_drawn_arc_in(&[end, through, start], World).unwrap();
        let on = [end, end + v(30.0, 0.0, 0.0), end + v(50.0, 20.0, 10.0), end + v(80.0, 20.0, 30.0)];
        let spline = sketch.add_drawn_wire_in(&on, World).unwrap();
        let tolerance = solidcraft_geom::TANGENT_CHAIN;
        let chain = |id: &str| wire_tangent_chain(&sketch, id, tolerance);
        assert_eq!(chain(&line), [line.clone(), arc.clone()]);
        assert_eq!(chain(&arc), [arc.clone(), line.clone()]);
        assert_eq!(chain(&spline), std::slice::from_ref(&spline), "a corner ends it");
        assert_eq!(chain("none"), ["none"], "an unknown curve alone");

        let segs = |id: &str| {
            let wire = sketch.wires.iter().find(|w| w.id == id).unwrap();
            solidcraft_kernel::path_segs(&solidcraft_kernel::PointPath { pieces: vec![crate::eval::wire_piece(wire).unwrap()] }).unwrap()
        };
        assert!(matches!(segs(&line)[..], [PathSeg::Line { .. }]));
        let [piece @ PathSeg::Arc { a, center, .. }] = segs(&arc)[..] else { panic!("the arc itself") };
        assert!((a.dist(center) - 50.0).abs() < 1e-9 && (piece.length().unwrap() - 25.0 * std::f64::consts::PI).abs() < 1e-9);
        assert_eq!(segs(&spline).iter().filter(|s| matches!(s, PathSeg::Bezier(_))).count(), 3, "a span between each two points");
        let controlled = sketch.add_drawn_control_in(&on, 3, World).unwrap();
        let wire = sketch.wires.iter().find(|w| w.id == controlled).unwrap();
        let piece = crate::eval::wire_piece(wire).unwrap();
        assert!(matches!(&piece, solidcraft_kernel::PointPiece::Spans(segs) if matches!(segs[..], [PathSeg::Bezier(_)])), "{piece:?}");
    }
}
