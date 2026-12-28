//! One face taken off a body whose neighbours close the gap by edges a heal knows, and the heal of
//! a flat chamfer strip.
//!
//! Such a strip lies between the face it was cut from (the top, say) and the walls under it: one
//! flat wall, and the rounds that wall runs into where the strips round them are gone. The walls
//! run on up to the top, and so do the edges between them. A strip beside it that stays ends on the
//! wall that has run on, in a new edge from the corner under the two strips up to the top.
//!
//! A strip beside it that bends away from the gap never meets that wall. It is cut off square
//! instead, by a small flat end face between the strip, the wall and the top ([`End`]). Such a face
//! goes with the strip on its other side.

use super::chamfer_run::{Side, clear_of_the_rest, meeting, runs_on, take_over_tolerance, walls_on_new_boundaries};
use super::cone::Cone;
use super::*;

/// The assembly a heal makes its edges in.
pub(super) struct Edges<'a> {
    pub asm: &'a mut Assembly,
    pub shared: &'a mut Shared,
}

/// An end face: a flat triangle that closes the end of a strip that stays, between the strip's own
/// edge `across`, from `corner` on the wall under it to the top, and `peak`, where that wall has
/// run on to the top.
pub(super) struct End {
    /// The strip's edge there, as the strip that goes used it.
    across: AUse,
    /// Whether that edge is straight and stays. A flat strip's curved one becomes a straight one.
    stays: bool,
    /// The corner on the wall.
    corner: u32,
    peak: Vec3,
}

/// The faces a heal takes off, and the end faces it makes.
pub(super) struct Taken<'a> {
    pub faces: &'a BTreeSet<usize>,
    pub ends: &'a [End],
}

/// The body without faces `taken`, with its end faces, checked. The vertices `moved` go where it
/// says, which only a straight edge that runs on along its own line follows, or an arc round its
/// cone or cylinder; `replace` gives, for a face that stays and its use
/// of an edge of `d` (with that use's ends, where they are now), the edges that take its place.
/// `None` where `replace` has none, an edge does not follow, or the faces do not close.
pub(super) fn without(
    body: &Body,
    rec: &Brep,
    mut asm: Assembly,
    taken: Taken,
    moved: &HashMap<u32, Vec3>,
    replace: impl Fn(&mut Edges, usize, u32, [(u32, Vec3); 2]) -> Result<Option<Vec<AUse>>>,
) -> Result<Option<Body>> {
    let size = body.size().max(1e-9);
    let (tol, q) = (size * 1e-6, size * 1e-7);
    let vertex_moves = |l: &Loop| matches!(l, Loop::Vertex { vertex } if moved.contains_key(vertex));
    if rec.faces.iter().any(|f| f.loops.iter().any(vertex_moves)) {
        return Ok(None);
    }
    let mut gap: BTreeSet<u32> =
        taken.faces.iter().filter_map(|d| asm.faces.get(*d)?.as_ref()).flat_map(|f| f.loops.iter().flatten()).map(|u| u.edge).collect();
    // (a strip an end face closes keeps its edge there)
    for end in taken.ends.iter().filter(|end| end.stays) {
        gap.remove(&end.across.edge);
    }
    let mut shared = Shared { q, vertices: HashMap::new(), lines: HashMap::new(), arcs: HashMap::new(), conics: HashMap::new() };
    for (i, v) in asm.vertices.iter().enumerate() {
        if !moved.contains_key(&(i as u32)) {
            shared.vertices.insert(key(Vec3::from(v.point), q), i as u32);
        }
    }
    let mut history = Vec::new();
    let mut rebuilt: Vec<(usize, AFace)> = Vec::new();
    for fi in (0..rec.faces.len()).filter(|f| !taken.faces.contains(f)) {
        let f = asm.faces.get(fi).and_then(Option::as_ref).ok_or_else(|| fail("face"))?.clone();
        if !f.loops.iter().flatten().any(|u| gap.contains(&u.edge) || corner_moves(&asm, moved, u)) {
            history.push(crate::record::from_face(0, fi, Change::Kept));
            continue;
        }
        let mut loops = Vec::with_capacity(f.loops.len());
        for l in &f.loops {
            let mut edges: Vec<AUse> = Vec::with_capacity(l.len() + 2);
            for u in l {
                let (va, vb) = asm.ends(u).ok_or_else(|| fail("edge"))?;
                let (from, to) = (position(&asm, moved, va)?, position(&asm, moved, vb)?);
                if gap.contains(&u.edge) {
                    let Some(made) = replace(&mut Edges { asm: &mut asm, shared: &mut shared }, fi, u.edge, [(va, from), (vb, to)])? else {
                        return Ok(None);
                    };
                    for new in &made {
                        take_over_tolerance(&mut asm, new.edge, u.edge, tol);
                    }
                    edges.extend(made);
                } else if corner_moves(&asm, moved, u) {
                    let (was_a, was_b) = (asm.point(va).ok_or_else(|| fail("vertex"))?, asm.point(vb).ok_or_else(|| fail("vertex"))?);
                    let straight = matches!(asm.edges.get(u.edge as usize).map(|e| &e.curve), Some(Curve::Line { .. }));
                    let stretched = if straight {
                        if !runs_on([was_a, was_b], [from, to], tol) {
                            return Ok(None);
                        }
                        shared.line(&mut asm, from, to)?
                    } else {
                        // round the cone of the strip, or the round wall, it is on
                        let on = rec.edges.get(u.edge as usize).map(faces_of).unwrap_or_default();
                        let round = on.iter().find_map(|f| {
                            let cone = cone_of(rec, *f)?;
                            cone_stretch(&asm, &cone, u.edge, from, to, tol).map(|(c, out)| (c, cone.axis, out))
                        });
                        let round = round.or_else(|| {
                            on.iter().find_map(|f| {
                                let Some(Side::Cylinder(w)) = Side::of(rec, *f) else { return None };
                                round_stretch(&asm, &w, u.edge, from, to, tol).map(|(c, out)| (c, Vec3::from(w.axis), out))
                            })
                        });
                        let Some((centre, axis, out)) = round else { return Ok(None) };
                        shared.arc(&mut asm, from, to, centre, axis, out)?
                    };
                    asm.piece(stretched.edge, u.edge);
                    edges.push(stretched);
                } else {
                    edges.push(u.clone());
                }
            }
            if edges.is_empty() {
                return Ok(None);
            }
            loops.push(edges);
        }
        rebuilt.push((fi, AFace { loops, domain: None, ..f }));
        history.push(crate::record::from_face(0, fi, Change::Modified));
    }
    walls_on_new_boundaries(&mut asm, rec, &mut rebuilt, size)?;
    for (fi, face) in &mut rebuilt {
        match surf_of(rec, *fi) {
            Some(Surf::Plane { .. } | Surf::Cylinder { .. }) => {}
            Some(Surf::Cone { .. }) => *face = run_over::wall_form(&mut asm, rec, *fi, face, size)?,
            _ => return Ok(None),
        }
    }
    let shell = taken.faces.first().and_then(|d| asm.faces.get(*d)?.as_ref()).map_or(0, |f| f.shell);
    for d in taken.faces {
        if let Some(slot) = asm.faces.get_mut(*d) {
            *slot = None;
        }
    }
    for (fi, face) in rebuilt {
        if let Some(slot) = asm.faces.get_mut(fi) {
            *slot = Some(face);
        }
    }
    for end in taken.ends {
        let Some(face) = end_face(&mut asm, &mut shared, end, shell)? else { return Ok(None) };
        asm.face(face);
        history.push(FaceProv { origins: Vec::new(), change: Change::Generated });
    }
    hold_end_vertices(&mut asm);
    let finished = asm.finish()?;
    let healed = crate::assemble::body_with_history(finished, &asm, body, history)?;
    if let Some(failure) = checked_locally(body, &healed)? {
        log::debug!("delete_faces: the body without faces {:?} fails its check: {failure}", taken.faces);
        return Ok(None);
    }
    Ok(clear_of_the_rest(&healed)?.then_some(healed))
}

/// The cone face `f` is on.
fn cone_of(rec: &Brep, f: usize) -> Option<Cone> {
    match surf_of(rec, f)? {
        Surf::Cone { v, a, half, .. } => Some(Cone { apex: v, axis: a, half }),
        _ => None,
    }
}

/// The curve in which a strip that stays, run on, meets the wall it ends on: one of the two is flat.
#[derive(Clone, Copy)]
enum Crossing {
    /// A flat strip and a wall.
    Flat(Side, Side),
    /// A curved strip and a flat wall's plane.
    Curved(Cone, Vec3),
}

impl Crossing {
    fn edge(&self, edges: &mut Edges, from: Vec3, to: Vec3, tol: f64) -> Result<Option<AUse>> {
        match self {
            Crossing::Flat(strip, wall) => meeting(edges.shared, edges.asm, (*strip, *wall), from, to, None, tol),
            Crossing::Curved(cone, n) => match cone.section(*n, from, to, edges.shared.q) {
                Some(curve) => edges.shared.conic(edges.asm, from, to, curve).map(Some),
                None => Ok(None),
            },
        }
    }
}

/// The flat triangle that closes the gap at `end`. `None` where its corners are on one line.
fn end_face(asm: &mut Assembly, shared: &mut Shared, end: &End, shell: usize) -> Result<Option<AFace>> {
    let (a, b) = asm.ends(&end.across).ok_or_else(|| fail("edge"))?;
    let (from, to) = (asm.point(a).ok_or_else(|| fail("vertex"))?, asm.point(b).ok_or_else(|| fail("vertex"))?);
    // The end face takes the place of the strip that went, so it runs the edge the same way.
    let Ok(plane) = solidcore_ops::datum::plane_through_points(arr(from), arr(to), arr(end.peak)) else { return Ok(None) };
    let square = solidcore_ops::cylinder_circle::square_axes(plane.x, arr(end.peak - from), plane.normal);
    let Some((u_axis, v_axis)) = square else { return Ok(None) };
    let across = if end.stays { AUse { given: None, ..end.across.clone() } } else { shared.line(asm, from, to)? };
    let outline = vec![across, shared.line(asm, to, end.peak)?, shared.line(asm, end.peak, from)?];
    Ok(Some(AFace {
        surface: Surface::Plane { origin: plane.origin, u_axis, v_axis },
        nurbs: None,
        natural_out: true,
        loops: vec![outline],
        shell,
        domain: None,
    }))
}

/// The body with flat strip `d` gone and the walls under it run on to the face it was cut from,
/// checked. `None` where it is no such strip, or the walls do not close the gap.
pub(super) fn heal_strip(body: &Body, rec: &Brep, d: usize) -> Result<Option<Body>> {
    let flat = matches!(surf_of(rec, d), Some(Surf::Plane { .. }));
    if flat { heal_strip_with(body, rec, &BTreeSet::from([d]), false) } else { Ok(None) }
}

/// [`heal_strip`] for the strips `faces` one after the other, flat or curved, with an end face at
/// each strip that stays and does not reach the wall beside it. Also the end faces of `body` that
/// went along, which closed the ends of strips of `faces`. `None` where one of them does not go.
pub(super) fn heal_with_ends(body: &Body, faces: &BTreeSet<usize>) -> Result<Option<(Body, Vec<usize>)>> {
    let mut healed: Option<Body> = None;
    // Where the faces still to go are now, and what each was in `body`.
    let mut left: Vec<usize> = faces.iter().copied().collect();
    let mut added = Vec::new();
    while let Some(d) = left.pop() {
        let on = healed.as_ref().unwrap_or(body);
        let rec = crate::native::shared_brep_record(on)?;
        if matches!(surf_of(&rec, d), Some(Surf::Cylinder { .. } | Surf::Sphere { .. } | Surf::Torus { .. })) {
            return Ok(None);
        }
        // The end faces sure to be some; else every one that may be.
        let mut next = None;
        for ends in [end_faces_beside(&rec, d, true), end_faces_beside(&rec, d, false)] {
            let del: BTreeSet<usize> = ends.into_iter().filter(|f| !left.contains(f)).chain([d]).collect();
            next = heal_strip_with(on, &rec, &del, true)?.map(|healed| (healed, del));
            if next.is_some() {
                break;
            }
        }
        let Some((next, del)) = next else { return Ok(None) };
        let was = |b: &Body, f: usize| {
            b.history()?.faces.get(f)?.origins.iter().find_map(|o| if let FaceOrigin::Face { operand: 0, face } = o { Some(*face) } else { None })
        };
        // An end face an earlier step made was no face of `body`.
        added.extend(del.into_iter().filter(|f| *f != d).filter_map(|f| if healed.is_some() { was(on, f) } else { Some(f) }));
        let count = next.history().map_or(0, |h| h.faces.len());
        for f in &mut left {
            let Some(now) = (0..count).find(|&i| was(&next, i) == Some(*f)) else { return Ok(None) };
            *f = now;
        }
        healed = Some(match &healed {
            Some(before) => {
                let history = crate::boolean_record::through(&next, 0, before.history());
                next.with_checked_history(history, &crate::record::counts(&[body]))
            }
            None => next,
        });
    }
    Ok(healed.map(|h| (h, added)))
}

/// The end faces ([`End`]) at the ends of strip `d`: flat triangles between it, the face it was
/// cut from, which borders `d` too, and a wall, which does not. Without `sure`, also those between
/// two faces neither of which borders `d`: at the end of a rounded edge a strip only touches the
/// face the next one was cut from. A flat corner between three chamfers looks the same.
fn end_faces_beside(rec: &Brep, d: usize, sure: bool) -> Vec<usize> {
    let across = |f: usize| -> Vec<usize> {
        let on = |e: &solidcore_record::brep::Edge| faces_of(e).into_iter().collect::<Vec<_>>();
        rec.edges.iter().map(on).filter(|fs| fs.contains(&f)).flatten().filter(|g| *g != f).collect()
    };
    let beside: BTreeSet<usize> = across(d).into_iter().collect();
    let triangle = |f: usize| {
        matches!(surf_of(rec, f), Some(Surf::Plane { .. }))
            && matches!(rec.faces.get(f).map(|f| &f.loops[..]), Some([Loop::Edges { edges }]) if edges.len() == 3)
    };
    let borders_top = |f: usize| across(f).into_iter().filter(|g| *g != d && beside.contains(g)).count() == 1;
    beside.iter().copied().filter(|&f| triangle(f) && (!sure || borders_top(f))).collect()
}

/// The outline of the faces `del`, strips and end faces beside them, as one: the uses of the edges
/// round them in order. `None` where they are not in one piece, or one has a hole.
fn outline_of(asm: &Assembly, del: &BTreeSet<usize>) -> Option<Vec<AUse>> {
    let mut faces = Vec::with_capacity(del.len());
    for d in del {
        match &asm.faces.get(*d)?.as_ref()?.loops[..] {
            [one] => faces.push(one.clone()),
            _ => return None,
        }
    }
    let mut outline = faces.pop()?;
    while !faces.is_empty() {
        let shared = |l: &Vec<AUse>| l.iter().map(|u| u.edge).find(|e| outline.iter().any(|u| u.edge == *e));
        let (at, e) = faces.iter().enumerate().find_map(|(i, l)| Some((i, shared(l)?)))?;
        outline = splice(&outline, &faces.remove(at), e)?;
    }
    Some(outline)
}

/// The body with the strip `del` gone (one strip, and the end faces beside it that go along) and
/// the walls under it run on to the face it was cut from, checked. With `cut`, a strip that stays
/// and does not reach the wall beside it is closed by an end face.
fn heal_strip_with(body: &Body, rec: &Brep, del: &BTreeSet<usize>, cut: bool) -> Result<Option<Body>> {
    let size = body.size().max(1e-9);
    let tol = size * 1e-6;
    let Some(outline) = outline_of(&Assembly::keeping_vertex_loops(rec)?, del).filter(|o| o.len() >= 3) else { return Ok(None) };
    let across = |u: &AUse| match faces_of(rec.edges.get(u.edge as usize)?)[..] {
        [a, b] if del.contains(&a) && !del.contains(&b) => Some((b, Side::of(rec, b))),
        [a, b] if del.contains(&b) && !del.contains(&a) => Some((a, Side::of(rec, a))),
        _ => None,
    };
    let Some(beside) = outline.iter().map(across).collect::<Option<Vec<_>>>() else { return Ok(None) };
    let Some(beside) = in_runs(&outline, &beside) else { return Ok(None) };
    // The flat faces beside it in turn as the one it was cut from; for a curved one with end faces
    // the round ones as well (the chamfer along the end of a rounded edge lies on that round).
    let curved = del.iter().any(|f| !matches!(surf_of(rec, *f), Some(Surf::Plane { .. })));
    let mut ways = Vec::new();
    for (at, (top, side, _)) in beside.iter().enumerate() {
        let (top, Some(side)) = (*top, *side) else { continue };
        if !(matches!(side, Side::Plane(..)) || cut && curved) {
            continue;
        }
        let asm = Assembly::keeping_vertex_loops(rec)?;
        let n = beside.len();
        // The walls in order round the strip, from the end of its edge on the top.
        let walls: Vec<Wall> = (1..n)
            .filter_map(|i| {
                let (face, side, uses) = beside.get((at + i) % n)?;
                Some(Wall {
                    face: *face,
                    side: *side,
                    cone: cone_of(rec, *face),
                    uses,
                    ends: [asm.ends(uses.first()?)?.0, asm.ends(uses.last()?)?.1],
                })
            })
            .collect();
        if let Some(found) = corners(&asm, &walls, (top, side), del, rec, cut, tol) {
            ways.push((at, (top, side), walls, found));
        }
    }
    // The fewest end faces first: a strip that reaches the round from one of the faces is cut off
    // when taken from another, and which one comes first in the outline says nothing.
    ways.sort_by_key(|(.., found)| found.cuts.len());
    for (at, (top, side), walls, Corners { moved, ended, ends, crossings, cuts }) in ways {
        let asm = Assembly::keeping_vertex_loops(rec)?;
        let on_top = |asm: &Assembly, v: u32| ends.get(&v).map_or_else(|| position(asm, &moved, v), |end| Ok(*end));
        let is_cut = |wall: &Wall| wall.uses.iter().any(|u| cuts.iter().any(|c| c.across.edge == u.edge));
        // The new edge between the top and `wall`, or the end face there; none where they no longer meet.
        let along = |edges: &mut Edges, wall: &Wall| -> Result<Option<Vec<AUse>>> {
            let [a, b] = wall.ends;
            let (from, to) = (on_top(edges.asm, a)?, on_top(edges.asm, b)?);
            if from.dist(to) <= size * 1e-6 {
                return Ok(Some(Vec::new()));
            }
            if is_cut(wall) {
                return Ok(Some(vec![edges.shared.line(edges.asm, from, to)?]));
            }
            let Some(across) = wall.side else { return Ok(None) };
            let mid = wall.uses.first().and_then(|u| edges.asm.edges.get(u.edge as usize)).and_then(|e| {
                let curve = solidcore_ops::eval_curve::ExactCurve::read(e.nurbs.as_deref().unwrap_or(&e.curve)).ok()?;
                curve.point(0.5 * (e.interval[0] + e.interval[1]))
            });
            Ok(meeting(edges.shared, edges.asm, (side, across), from, to, mid, tol)?.map(|u| vec![u]))
        };
        let on_it: Vec<u32> = beside.get(at).map(|b| b.2.iter().map(|u| u.edge).collect()).unwrap_or_default();
        let taken = Taken { faces: del, ends: &cuts };
        let healed = without(body, rec, asm, taken, &moved, |edges, face, edge, [(va, from), (vb, to)]| {
            if face == top {
                if on_it.first() != Some(&edge) {
                    return Ok(Some(Vec::new()));
                }
                // The strip ran its outline one way and the top runs the shared edge the other, so
                // the top takes the walls' new edges as the strip ran them. A strip that runs on has
                // its edge on the top already.
                let runs = walls.iter().filter(|w| !w.uses.iter().any(|u| ended.contains(&u.edge))).map(|w| along(edges, w));
                return Ok(runs.collect::<Result<Option<Vec<_>>>>()?.map(|runs| runs.into_iter().flatten().collect()));
            }
            // From the corner `v` on a wall up to `x` or back, where the strip that stays ends on it.
            let up = |edges: &mut Edges, v: u32, a: Vec3, b: Vec3| match crossings.get(&v) {
                Some(crossing) => crossing.edge(edges, a, b, tol),
                None => edges.shared.line(edges.asm, a, b).map(Some),
            };
            if ended.contains(&edge) {
                let corner = if ends.contains_key(&va) { va } else { vb };
                return Ok(up(edges, corner, from, to)?.map(|u| vec![u]));
            }
            if cuts.iter().any(|end| end.across.edge == edge) {
                return edges.shared.line(edges.asm, from, to).map(|u| Some(vec![u]));
            }
            let Some(wall) = walls.iter().find(|w| w.uses.iter().any(|u| u.edge == edge)) else { return Ok(None) };
            if wall.uses.first().is_none_or(|u| u.edge != edge) {
                // one new edge takes the place of the whole run
                return Ok(Some(Vec::new()));
            }
            let Some(run) = along(edges, wall)? else { return Ok(None) };
            // (the wall runs its edges the other way round)
            let [vb, va] = wall.ends;
            let (from, to) = (position(edges.asm, &moved, va)?, position(edges.asm, &moved, vb)?);
            let mut made = Vec::with_capacity(3);
            if let Some(end) = ends.get(&va) {
                let Some(u) = up(edges, va, from, *end)? else { return Ok(None) };
                made.push(u);
            }
            made.extend(run.into_iter().rev().map(|u| AUse { forward: !u.forward, ..u }));
            if let Some(end) = ends.get(&vb) {
                let Some(u) = up(edges, vb, *end, to)? else { return Ok(None) };
                made.push(u);
            }
            Ok(Some(made))
        });
        match healed {
            Ok(Some(healed)) => return Ok(Some(healed)),
            Err(e) if stopped() => return Err(e),
            Err(e) => log::debug!("delete_faces: running the walls under strip {del:?} on to face {top} failed: {e}"),
            Ok(None) => {}
        }
    }
    Ok(None)
}

/// A face beside a strip: the strip's uses of its edges on that face, in a row, and the corners
/// they start and end at.
struct Wall<'a> {
    face: usize,
    /// Its surface, where that is flat or a cylinder.
    side: Option<Side>,
    /// Its cone, where it is one.
    cone: Option<Cone>,
    uses: &'a [AUse],
    ends: [u32; 2],
}

/// The faces beside a strip in order round its `outline`, `beside` naming the one across each
/// edge, with the strip's uses on it: a heal can leave a border in several edges, one after the
/// other. `None` where a face is beside the strip at two places.
fn in_runs<S: Copy>(outline: &[AUse], beside: &[(usize, S)]) -> Option<Vec<(usize, S, Vec<AUse>)>> {
    let n = outline.len();
    let before = |i: usize| beside.get((i + n - 1) % n).map(|b| b.0);
    let start = (0..n).find(|&i| before(i) != beside.get(i).map(|b| b.0))?;
    let mut runs: Vec<(usize, S, Vec<AUse>)> = Vec::with_capacity(n);
    for i in (0..n).map(|k| (start + k) % n) {
        let (&(face, side), u) = (beside.get(i)?, outline.get(i)?);
        match runs.last_mut() {
            Some((last, _, uses)) if *last == face => uses.push(u.clone()),
            _ => runs.push((face, side, vec![u.clone()])),
        }
    }
    (runs.iter().map(|r| r.0).collect::<BTreeSet<_>>().len() == runs.len()).then_some(runs)
}

/// Whether edge `u` is straight, whatever curve holds it, within its own tolerance.
fn is_straight(asm: &Assembly, u: &AUse, tol: f64) -> bool {
    let Some(e) = asm.edges.get(u.edge as usize) else { return false };
    if matches!(e.curve, Curve::Line { .. }) {
        return true;
    }
    let Ok(curve) = solidcore_ops::eval_curve::ExactCurve::read(e.nurbs.as_deref().unwrap_or(&e.curve)) else { return false };
    let [from, to] = e.interval;
    let points: Option<Vec<Vec3>> = (0..=8).map(|i| curve.point(from + (to - from) * f64::from(i) / 8.0)).collect();
    let Some([a, inner @ .., b]) = points.as_deref() else { return false };
    let within = tol.max(e.tolerance);
    a.dist(*b) > within && inner.iter().all(|p| solidcore_ops::measure::distance_to_line(arr(*a), arr(*b - *a), arr(*p)) <= within)
}

/// The line two planes meet in: a point of it and its direction.
fn along_both(a: (Vec3, f64), b: (Vec3, f64)) -> Option<(Vec3, Vec3)> {
    let plane = |(n, d): (Vec3, f64)| solidcore_ops::face_pair::OutwardPlane { point: arr(n * d), outward: arr(n) };
    let line = solidcore_ops::mid_joint::planes_meeting(&plane(a), &plane(b)).ok().flatten()?;
    Some((Vec3::from(line.point), Vec3::from(line.direction)))
}

/// What the corners round a strip do when it goes.
struct Corners {
    /// Where the vertices that move go.
    moved: HashMap<u32, Vec3>,
    /// The strip's edges on other strips, which stay and end on the wall beside them.
    ended: BTreeSet<u32>,
    /// By the corner under a strip that stays, where the new edge on the wall reaches the top.
    ends: HashMap<u32, Vec3>,
    /// By the same corner, what that edge is where the strip runs on to the wall.
    crossings: HashMap<u32, Crossing>,
    /// The end faces of the strips that stay and do not reach the wall.
    cuts: Vec<End>,
}

/// [`Corners`] of the walls under strip `del`: each corner goes to the top along the one edge that
/// runs from it between its two walls. Where there is none, the first or last wall is a strip that
/// stays: it and the wall beside it meet in a new edge from the corner to the top, and its edge on
/// the top runs on, or back, to there. Where they do not meet and `cut` says so, an end face closes
/// that strip. `None` where a corner does none of these.
fn corners(asm: &Assembly, walls: &[Wall], (top, side): (usize, Side), del: &BTreeSet<usize>, rec: &Brep, cut: bool, tol: f64) -> Option<Corners> {
    let curved = del.iter().any(|f| !matches!(surf_of(rec, *f), Some(Surf::Plane { .. })));
    let faces = |k: usize| rec.edges.get(k).map(faces_of).unwrap_or_default();
    let at_vertex = |v: u32| (0..rec.edges.len()).filter(move |k| rec.edges.get(*k).is_some_and(|e| e.vertices.contains(&v)));
    // The one straight edge from `v` that is not of `del` nor of `strip`, and the point at its other end.
    let kept = |v: u32, strip: Option<usize>| -> Option<(usize, Vec3)> {
        let mut at_v = at_vertex(v).filter(|k| !faces(*k).iter().any(|f| del.contains(f) || strip == Some(*f)));
        let (Some(k), None) = (at_v.next(), at_v.next()) else { return None };
        let edge = asm.edges.get(k)?;
        let far = edge.vertices.into_iter().find(|w| *w != v)?;
        matches!(edge.curve, Curve::Line { .. }).then(|| Some((k, asm.point(far)?))).flatten()
    };
    // Where the edge from `far` to `at` runs on, or back, to all of `sides`, the first of which it
    // crosses: at a corner that is there already, where there is one.
    let there: Vec<Vec3> = walls.iter().flat_map(|w| w.ends).filter_map(|v| asm.point(v)).collect();
    let reach = |at: Vec3, far: Vec3, sides: &[Side]| -> Option<Vec3> {
        let x = sides.first()?.meets(at, far, tol)?;
        let x = there.iter().copied().find(|p| p.dist(x) <= tol).unwrap_or(x);
        (x.is_finite() && runs_on([far, at], [far, x], tol) && sides.iter().all(|s| s.holds(x, tol))).then_some(x)
    };
    let mut found = Corners { moved: HashMap::new(), ended: BTreeSet::new(), ends: HashMap::new(), crossings: HashMap::new(), cuts: Vec::new() };
    let last = walls.len().checked_sub(2)?;
    for (i, pair) in walls.windows(2).enumerate() {
        let [u, w] = pair else { return None };
        let v = u.ends[1];
        let at = asm.point(v)?;
        // On the top already: the far corner of an end face that goes along.
        if del.len() > 1 && side.holds(at, tol) {
            continue;
        }
        // The first or last wall, its corner on the top, and the wall beside it.
        let outer = || [(i == 0, u, u.ends[0], w), (i == last, w, w.ends[1], u)].into_iter().filter(|s| s.0).map(|(_, a, t, b)| (a, t, b));
        if let (Some(one), Some(other)) = (u.side, w.side)
            && let Some(x) = kept(v, None).and_then(|(_, far)| reach(at, far, &[side, one, other]))
        {
            found.moved.insert(v, x);
            // The wall across the end of the strip had an edge on the top past the new corner,
            // where the strip cut into the top: it ends there now.
            for (across, t, _) in outer() {
                // A round one's edge there is an arc, which ends sooner or later on its circle.
                let at_t = |k: &usize| faces(*k).contains(&across.face) && !faces(*k).iter().any(|f| del.contains(f));
                let (arc, p) = (at_vertex(t).find(at_t).and_then(|k| asm.edges.get(k)), asm.point(t)?);
                if let (Some(Side::Cylinder(round)), Some(arc)) = (across.side, arc)
                    && !matches!(arc.curve, Curve::Line { .. })
                    && let Some(far) = arc.vertices.into_iter().find(|w| *w != t).and_then(|w| asm.point(w))
                {
                    if p.dist(x) > tol
                        && p.dist(x) < p.dist(far)
                        && round.same_circle(arr(p), arr(x), tol)
                        && round.same_circle(arr(p), arr(far), tol)
                    {
                        found.moved.insert(t, x);
                    }
                    continue;
                }
                let back = kept(t, None)
                    .zip(asm.point(t))
                    .filter(|((_, far), p)| p.dist(x) > tol && x.dist(*far) < p.dist(*far) && runs_on([*far, *p], [*far, x], tol));
                if back.is_some() {
                    found.moved.insert(t, x);
                }
            }
            continue;
        }
        let ending = outer().find_map(|(staying, t, wall)| {
            let ([edge], Some(wall)) = (staying.uses, wall.side) else { return None };
            if !wall.holds(at, tol) {
                return None;
            }
            // Strips that run smoothly into each other meet along a straight line, and only at a
            // corner does one run on to a round wall, or a curved one to a flat wall.
            let smooth = is_straight(asm, edge, tol);
            let on_top = asm.point(t)?;
            let (x, crossing) = match (staying.side, staying.cone, wall) {
                (Some(strip @ Side::Plane(..)), _, wall) if strip.holds(at, tol) && (!smooth || matches!(wall, Side::Plane(..))) => {
                    (reach(on_top, kept(t, None)?.1, &[wall, strip, side])?, Crossing::Flat(strip, wall))
                }
                (_, Some(cone), Side::Plane(n, d)) if !smooth => {
                    let Side::Plane(top_n, top_d) = side else { return None };
                    let x = along_both((n, d), (top_n, top_d)).and_then(|(p, u)| {
                        let hits = cone.line_hits(p, u, tol);
                        hits.into_iter().min_by(|a, b| a.dist(on_top).total_cmp(&b.dist(on_top)))
                    })?;
                    (x, Crossing::Curved(cone, n))
                }
                _ => return None,
            };
            Some((edge.edge, t, x, crossing))
        });
        if let Some((edge, t, x, crossing)) = ending {
            found.moved.insert(t, x);
            found.ended.insert(edge);
            found.ends.insert(v, x);
            found.crossings.insert(v, crossing);
            continue;
        }
        let end = outer().filter(|_| cut).find_map(|(staying, t, wall)| {
            let ([across], Some(on)) = (staying.uses, wall.side) else { return None };
            let on_top = asm.point(t)?;
            let stays = is_straight(asm, across, tol);
            if !stays && !matches!(staying.side, Some(Side::Plane(..))) {
                return None;
            }
            let narrow = |length: f64| at.dist(on_top) <= length;
            // The edge the wall runs into the next one at, under the strip that stays.
            let x = if let Some((k, far)) = kept(v, Some(staying.face)) {
                let next = faces(k).into_iter().find(|f| *f != wall.face).filter(|_| faces(k).contains(&wall.face))?;
                let borders = |v: u32, f: usize| at_vertex(v).any(|k| faces(k).contains(&staying.face) && faces(k).contains(&f));
                // A flat neighbour may be the wall itself, taken for a strip: a strip borders the
                // top as well. A curved strip lies on a round wall.
                let strip = if staying.side.is_some() {
                    borders(t, top)
                } else {
                    !curved || matches!(on, Side::Cylinder(_)) || matches!(side, Side::Cylinder(_))
                };
                // A chamfer is narrower than the wall it leaves: a drafted wall under a lip is not.
                if !strip || !borders(v, next) || !narrow(at.dist(far)) {
                    return None;
                }
                reach(at, far, &[side, on])?
            } else if let Side::Cylinder(round) = on {
                // Two flat strips in a mitre over the round of an inside corner: the one that stays
                // ends in the mitre, from where the round goes straight up.
                let longest = walls.iter().filter_map(|w| Some(asm.point(w.ends[0])?.dist(asm.point(w.ends[1])?))).fold(0.0, f64::max);
                if curved || !narrow(longest) {
                    return None;
                }
                let x = side.meets(at, at + Vec3::from(round.axis) * longest, tol)?;
                there.iter().copied().find(|p| p.dist(x) <= tol).unwrap_or(x)
            } else {
                // The strip that stays ends there with the one that goes (the chamfer of an upright
                // edge, between those round its two ends): the edge beside it on the top runs on.
                let round = matches!(side, Side::Cylinder(_));
                let (_, far) = kept(t, Some(staying.face))?;
                let [a, b] = wall.ends;
                // (narrower than both faces it lies between, as above)
                if staying.side.is_some() && !round || !narrow(asm.point(a)?.dist(asm.point(b)?)) || !narrow(on_top.dist(far)) {
                    return None;
                }
                reach(on_top, far, &[on, side])?
            };
            (x.dist(at) > tol && x.dist(on_top) > tol).then(|| End { across: across.clone(), stays, corner: v, peak: x })
        })?;
        found.ends.insert(end.corner, end.peak);
        found.cuts.push(end);
    }
    Some(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A border in several edges is one run, also where the outline starts in the middle of it. A
    /// face beside the strip at two places is refused.
    #[test]
    fn the_edges_on_one_face_beside_a_strip_are_one_run() {
        let outline: Vec<AUse> = (0..5).map(|edge| AUse { edge, forward: true, given: None }).collect();
        let side = Side::Plane(Vec3::Z, 0.0);
        let runs = |faces: [usize; 5]| {
            let beside = faces.map(|f| (f, side));
            in_runs(&outline, &beside)
                .map(|runs| runs.into_iter().map(|(f, _, uses)| (f, uses.iter().map(|u| u.edge).collect::<Vec<_>>())).collect::<Vec<_>>())
        };
        assert_eq!(runs([7, 7, 4, 5, 6]), Some(vec![(7, vec![0, 1]), (4, vec![2]), (5, vec![3]), (6, vec![4])]));
        assert_eq!(runs([7, 4, 5, 6, 7]), Some(vec![(4, vec![1]), (5, vec![2]), (6, vec![3]), (7, vec![4, 0])]));
        assert_eq!(runs([7, 4, 7, 5, 6]), None);
    }
}
