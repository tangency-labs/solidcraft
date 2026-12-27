//! A run of chamfer strips, flat ones and curved ones side by side (the chamfer along the whole
//! edge of a profile with rounded corners), taken off together.
//!
//! Each strip of such a run lies between two faces that stay (the top and a wall, say) and meets
//! the next strip along an edge across the run. So nothing has to be searched for: the sharp edge a
//! strip leaves is where its two faces meet, and the corner between two strips is on the edge that
//! already runs between two of the faces that stay (the ruling between a wall and the round it
//! runs into), carried on to the face across it. That holds where the walls are tangent to each
//! other, which three surfaces met at one point do not decide.
//!
//! Where the run ends beside a strip that stays, that strip's plane runs on until it meets the new
//! sharp edge, and cuts the wall in between in its section of it.
//!
//! Not taken off: a run that ends beside a bend so shallow that the strip that stays would run on
//! past the whole round into the next wall, and a round end of half a turn or more under a sloping
//! top.

use super::*;

/// How much further than the nearer one the point past a strip's end may lie and still be a tie: a
/// joint 0.5 degrees off tangent (a part from another system) is off by about 3 % on a round 8
/// times the chamfer's size, and by more on a larger one, where the nearer point is taken.
const NEAR_TIE: f64 = 1.05;

/// The surface of a face that stays.
#[derive(Clone, Copy)]
pub(super) enum Side {
    Plane(Vec3, f64),
    Cylinder(Wrap),
}

impl Side {
    pub(super) fn of(rec: &Brep, f: usize) -> Option<Side> {
        match surf_of(rec, f)? {
            Surf::Plane { n, d } => Some(Side::Plane(n, d)),
            Surf::Cylinder { o, a, r, .. } => Some(Side::Cylinder(Wrap { origin: arr(o), axis: arr(a), radius: r })),
            _ => None,
        }
    }

    pub(super) fn holds(&self, p: Vec3, tol: f64) -> bool {
        match self {
            Side::Plane(n, d) => on_plane(p, (*n, *d), tol),
            Side::Cylinder(w) => w.on_wall(arr(p), tol),
        }
    }

    /// Where the line from `far` through `end` meets this side: the point nearest to `end`. A
    /// strip runs into a round where its edge touches the round's rim, midway between the two
    /// points where the edge's line crosses the wall below, so there it is the one past `end`,
    /// where the strips that go lay, and not the one round-off makes nearer. A round the wall runs
    /// into at an angle has no such tie: the strip ends at its near side.
    pub(super) fn meets(&self, end: Vec3, far: Vec3, tol: f64) -> Option<Vec3> {
        match self {
            Side::Plane(n, d) => {
                solidcore_ops::cap::line_planes_points(arr(end), arr(far), &[(arr(*n), *d)], tol).first().map(|(_, p)| Vec3::from(*p))
            }
            Side::Cylinder(w) => {
                let (along, length) = (far - end, far.dist(end));
                if length <= tol {
                    return None;
                }
                let hits: Vec<Vec3> = w.line_hits(arr(end), arr(along * (1.0 / length)), tol).into_iter().map(Vec3::from).collect();
                let nearest = |hits: &mut dyn Iterator<Item = Vec3>| hits.min_by(|a, b| a.dist(end).total_cmp(&b.dist(end)));
                let past = nearest(&mut hits.iter().copied().filter(|p| p.dist(far) >= length));
                let any = nearest(&mut hits.iter().copied())?;
                Some(past.filter(|p| p.dist(end) <= NEAR_TIE * any.dist(end) + tol).unwrap_or(any))
            }
        }
    }
}

/// Whether the straight edge from `was[0]` to `was[1]` can become the one from `now[0]` to
/// `now[1]`: on the same line, running the same way.
pub(super) fn runs_on(was: [Vec3; 2], now: [Vec3; 2], tol: f64) -> bool {
    let along = was[1] - was[0];
    let on = |p: Vec3| solidcore_ops::measure::distance_to_line(arr(was[0]), arr(along), arr(p)) <= tol;
    let at = |p: Vec3| cad_geom::lean_geom::line_param(was[0], along, p);
    now.into_iter().all(on) && at(now[0]) < at(now[1])
}

/// One strip of the run: its two edges on the faces that stay, and those faces.
struct Strip {
    along: [(u32, usize); 2],
    across: [u32; 2],
}

/// The strips of `del`, by face, where each has four edges, two of them opposite each other on
/// faces that stay, and at least one of the others on another strip.
fn strips(asm: &Assembly, efaces: &HashMap<u32, Vec<usize>>, del: &BTreeSet<usize>) -> Option<BTreeMap<usize, Strip>> {
    let across_edge = |d: usize, e: u32| match efaces.get(&e)?[..] {
        [a, b] if a == d => Some(b),
        [a, b] if b == d => Some(a),
        _ => None,
    };
    let mut found = BTreeMap::new();
    for &d in del {
        let [l] = &asm.faces.get(d)?.as_ref()?.loops[..] else { return None };
        let [e0, e1, e2, e3] = &l[..] else { return None };
        let edges = [e0.edge, e1.edge, e2.edge, e3.edge];
        let beside = [across_edge(d, edges[0])?, across_edge(d, edges[1])?, across_edge(d, edges[2])?, across_edge(d, edges[3])?];
        let gone = beside.map(|f| del.contains(&f));
        let strip = match gone {
            [a, false, c, false] if a || c => Strip { along: [(edges[1], beside[1]), (edges[3], beside[3])], across: [edges[0], edges[2]] },
            [false, b, false, d] if b || d => Strip { along: [(edges[0], beside[0]), (edges[2], beside[2])], across: [edges[1], edges[3]] },
            _ => return None,
        };
        found.insert(d, strip);
    }
    Some(found)
}

/// The gap's new corners.
#[derive(Default)]
struct Corners {
    /// Where each edge across the run draws together.
    at: HashMap<u32, Vec3>,
    /// The corners of the faces that stay which go there.
    moved: HashMap<u32, Vec3>,
}

impl Corners {
    /// Moves vertex `v` to `x`, unless another strip already sent it elsewhere.
    fn send(&mut self, v: u32, x: Vec3, tol: f64) -> Option<()> {
        (self.moved.entry(v).or_insert(x).dist(x) <= tol).then_some(())
    }
}

/// The new corner of every edge across the run. `None` where one has none, or it is not on every
/// face that has to meet there.
fn corners(asm: &Assembly, rec: &Brep, efaces: &HashMap<u32, Vec<usize>>, strips: &BTreeMap<usize, Strip>, tol: f64) -> Option<Corners> {
    // The edges that stay, at each vertex.
    let mut kept: HashMap<u32, BTreeSet<u32>> = HashMap::new();
    for (&e, fs) in efaces {
        if !fs.iter().any(|f| strips.contains_key(f)) {
            for v in asm.edges.get(e as usize)?.vertices {
                kept.entry(v).or_default().insert(e);
            }
        }
    }
    let at_vertex = |v: u32| kept.get(&v).map(|s| s.iter().copied().collect::<Vec<u32>>()).unwrap_or_default();
    // The straight edge `e` from its end `v` on: the end, and its far end.
    let line = |e: u32, v: u32| {
        let edge = asm.edges.get(e as usize)?;
        let far = edge.vertices.into_iter().find(|w| *w != v)?;
        matches!(edge.curve, Curve::Line { .. }).then_some(())?;
        Some((asm.point(v)?, asm.point(far)?))
    };
    let mut found = Corners::default();
    for strip in strips.values() {
        for &e in &strip.across {
            if found.at.contains_key(&e) {
                continue;
            }
            // The faces along each side of the run here, and the edge's end on that side.
            let mut sides: [(u32, Vec<Side>); 2] = [(0, Vec::new()), (0, Vec::new())];
            let ends = asm.edges.get(e as usize)?.vertices;
            for (slot, (along, face)) in sides.iter_mut().zip(strip.along) {
                let on = asm.edges.get(along as usize)?.vertices;
                slot.0 = ends.into_iter().find(|v| on.contains(v))?;
                slot.1.push(Side::of(rec, face)?);
            }
            if sides[0].0 == sides[1].0 {
                return None;
            }
            let mut beside = None;
            for f in efaces.get(&e)? {
                match strips.get(f) {
                    Some(other) if !std::ptr::eq(other, strip) => {
                        for (along, face) in other.along {
                            let on = asm.edges.get(along as usize)?.vertices;
                            let slot = sides.iter_mut().find(|s| on.contains(&s.0))?;
                            slot.1.push(Side::of(rec, face)?);
                        }
                    }
                    Some(_) => {}
                    None => beside = Some(Side::of(rec, *f)?),
                }
            }
            let [(va, on_a), (vb, on_b)] = &sides;
            let (ka, kb) = (at_vertex(*va), at_vertex(*vb));
            // Where the edge that stays at one end, run on, meets the faces along the other side: a
            // plane decides the point better than a cylinder its line may only touch.
            let run_on = |k: &[u32], v: u32, onto: &[Side]| {
                let [k] = k else { return None };
                let (end, far) = line(*k, v)?;
                let flat = onto.iter().find(|s| matches!(s, Side::Plane(..))).or(onto.first())?;
                flat.meets(end, far, tol)
            };
            let (by_a, by_b) = (run_on(&ka, *va, on_b), run_on(&kb, *vb, on_a));
            let (from, moves) = match (beside, ka.len(), kb.len()) {
                // Between two strips that go, or at a face across the end of the run.
                (None, 0 | 1, 0 | 1) | (Some(_), 1, 1) => ([by_b, by_a], vec![(*va, &ka), (*vb, &kb)]),
                // Beside a strip that stays, the wall running on past its foot.
                (Some(Side::Plane(..)), 1, 2) => ([by_a, None], vec![(*va, &ka)]),
                (Some(Side::Plane(..)), 2, 1) => ([by_b, None], vec![(*vb, &kb)]),
                _ => return None,
            };
            // On every face that meets there, and on the line of every edge it carries on: a line
            // that splits the top does not turn to a corner the wall's edge runs up to.
            let fits = |x: &Vec3| {
                let carried = |(v, k): &(u32, &Vec<u32>)| {
                    k.iter().all(|e| line(*e, *v).is_some_and(|(end, far)| x.dist(far) <= tol || runs_on([far, end], [far, *x], tol)))
                };
                x.is_finite() && on_a.iter().chain(on_b).chain(&beside).all(|s| s.holds(*x, tol)) && moves.iter().all(carried)
            };
            let x = from.into_iter().flatten().find(fits)?;
            for (v, _) in moves {
                found.send(v, x, tol)?;
            }
            found.at.insert(e, x);
        }
    }
    Some(found)
}

/// The edge from `x` to `y` where sides `a` and `b` meet; the side of a circle it goes round is
/// that of `mid`, a point of the edge it replaces. `None` where they meet in no line or conic.
pub(super) fn meeting(
    shared: &mut Shared,
    asm: &mut Assembly,
    (a, b): (Side, Side),
    x: Vec3,
    y: Vec3,
    mid: Option<Vec3>,
    tol: f64,
) -> Result<Option<AUse>> {
    let (n, d, w) = match (a, b) {
        (Side::Plane(..), Side::Plane(..)) => return shared.line(asm, x, y).map(Some),
        (Side::Plane(n, d), Side::Cylinder(w)) | (Side::Cylinder(w), Side::Plane(n, d)) => (n, d, w),
        (Side::Cylinder(_), Side::Cylinder(_)) => return Ok(None),
    };
    if w.runs_along_axis(arr(x), arr(y), tol) {
        return shared.line(asm, x, y).map(Some);
    }
    if let Some(centre) = w.plane_circle(arr(n), d, arr(x), arr(y), tol)
        && let Some(mid) = mid
    {
        let out = mid - Vec3::from(w.centre_at(arr(mid)));
        return shared.arc(asm, x, y, Vec3::from(centre), Vec3::from(w.axis), out).map(Some);
    }
    match w.plane_section(arr(n), arr(x), arr(y), shared.q) {
        Some(curve) => shared.conic(asm, x, y, curve).map(Some),
        None => Ok(None),
    }
}

/// Puts the new circles round cylinder face `face`, or with `kept` the ones that stay, on the
/// quarters of its frame, where a circle is a line of the face's form: square to the axis, and
/// their ends on a quarter's end they miss only by round-off (a piece of no length there has no
/// pcurve proved, or two control points in one place). Returns the edges it changed.
fn circles_on_quarters(asm: &mut Assembly, face: &AFace, w: &Wrap, q: f64, kept: bool) -> BTreeSet<u32> {
    use solidcraft_kernel_services::brep::form;
    let mut changed = BTreeSet::new();
    let Some(on) = form::frame_of(&face.surface) else { return changed };
    for u in face.loops.iter().flatten() {
        let Some(edge) =
            asm.edges.get_mut(u.edge as usize).filter(|e| if kept { e.source.is_some() } else { e.source.is_none() && e.nurbs.is_none() })
        else {
            continue;
        };
        let Curve::Circle { frame, radius } = &edge.curve else { continue };
        let Some(ends) = solidcore_ops::label::curve_interval(&edge.curve, edge.nurbs.as_ref(), edge.interval) else { continue };
        let Some((x_axis, y_axis)) = solidcore_ops::cylinder_circle::square_axes(frame.x_axis, frame.y_axis, w.axis) else { continue };
        let square = Curve::Circle { frame: Frame { origin: frame.origin, x_axis, y_axis }, radius: *radius };
        let (label, ends) = form::on_frame(&square, ends, &on, q * 10.0).unwrap_or((square, ends));
        let ends = ends.map(|t| solidcore_ops::cylinder_circle::angle_to_quarter(t, w.radius, q));
        if let Some((form, interval)) = form::curve(&label, ends) {
            (edge.curve, edge.nurbs, edge.interval) = (label, Some(form), interval);
            changed.insert(u.edge);
        }
    }
    changed
}

/// The body with the strips `del` gone and the faces along them run on to meet, checked. `None`
/// where they are no such run, or the faces do not close it.
pub(super) fn heal(body: &Body, rec: &Brep, del: &BTreeSet<usize>) -> Result<Option<Body>> {
    let size = body.size().max(1e-9);
    let (tol, q) = (size * 1e-6, size * 1e-7);
    let mut asm = Assembly::keeping_vertex_loops(rec)?;
    let mut efaces: HashMap<u32, Vec<usize>> = HashMap::new();
    for (i, f) in asm.faces.iter().enumerate() {
        for u in f.iter().flat_map(|f| &f.loops).flatten() {
            let fs = efaces.entry(u.edge).or_default();
            if !fs.contains(&i) {
                fs.push(i);
            }
        }
    }
    let Some(strips) = strips(&asm, &efaces, del) else { return Ok(None) };
    let Some(Corners { at, moved }) = corners(&asm, rec, &efaces, &strips, tol) else { return Ok(None) };
    let vertex_moves = |l: &Loop| matches!(l, Loop::Vertex { vertex } if moved.contains_key(vertex));
    if rec.faces.iter().enumerate().any(|(i, f)| !del.contains(&i) && f.loops.iter().any(vertex_moves)) {
        return Ok(None);
    }
    let mut shared = Shared { q, vertices: HashMap::new(), lines: HashMap::new(), arcs: HashMap::new(), conics: HashMap::new() };
    for (i, v) in asm.vertices.iter().enumerate() {
        if !moved.contains_key(&(i as u32)) {
            shared.vertices.insert(key(Vec3::from(v.point), q), i as u32);
        }
    }
    // The corner strip `d` draws together to at its vertex `v`.
    let foot = |asm: &Assembly, d: &Strip, v: u32| {
        d.across.iter().find(|e| asm.edges.get(**e as usize).is_some_and(|e| e.vertices.contains(&v))).and_then(|e| at.get(e)).copied()
    };
    let mut history = Vec::new();
    let mut rebuilt: Vec<(usize, AFace)> = Vec::new();
    for fi in (0..rec.faces.len()).filter(|f| !del.contains(f)) {
        let f = asm.faces.get(fi).and_then(Option::as_ref).ok_or_else(|| fail("face"))?.clone();
        let on_gap = |u: &AUse| on_gap(&efaces, del, u.edge);
        if !f.loops.iter().flatten().any(|u| on_gap(u) || corner_moves(&asm, &moved, u)) {
            history.push((fi, crate::record::from_face(0, fi, Change::Kept)));
            continue;
        }
        let Some(own) = Side::of(rec, fi) else { return Ok(None) };
        let mut loops = Vec::with_capacity(f.loops.len());
        for l in &f.loops {
            let mut edges: Vec<AUse> = Vec::with_capacity(l.len() + 2);
            for u in l {
                let (va, vb) = asm.ends(u).ok_or_else(|| fail("edge"))?;
                let (a, b) = (position(&asm, &moved, va)?, position(&asm, &moved, vb)?);
                if !on_gap(u) {
                    if !corner_moves(&asm, &moved, u) {
                        edges.push(u.clone());
                        continue;
                    }
                    let (was_a, was_b) = (asm.point(va).ok_or_else(|| fail("vertex"))?, asm.point(vb).ok_or_else(|| fail("vertex"))?);
                    let straight = matches!(asm.edges.get(u.edge as usize).map(|e| &e.curve), Some(Curve::Line { .. }));
                    if a.dist(b) <= q * 10.0 {
                        continue;
                    }
                    if !straight || !runs_on([was_a, was_b], [a, b], tol) {
                        return Ok(None);
                    }
                    let stretched = shared.line(&mut asm, a, b)?;
                    asm.piece(stretched.edge, u.edge);
                    edges.push(stretched);
                    continue;
                }
                let gone = efaces.get(&u.edge).into_iter().flatten().find_map(|d| strips.get(d)).ok_or_else(|| fail("strip"))?;
                // The points the boundary runs through, each stretch with the face across it.
                let mut run: Vec<(Vec3, Vec3, Side, Option<Vec3>)> = Vec::new();
                if let Some((_, across)) = gone.along.iter().find(|(e, _)| *e != u.edge).filter(|_| gone.along.iter().any(|(e, _)| *e == u.edge)) {
                    let (Some(x), Some(y)) = (foot(&asm, gone, va), foot(&asm, gone, vb)) else { return Ok(None) };
                    let Some(across) = Side::of(rec, *across) else { return Ok(None) };
                    let edge = asm.edges.get(u.edge as usize).ok_or_else(|| fail("edge"))?;
                    let mid = solidcore_ops::eval_curve::ExactCurve::read(edge.nurbs.as_ref().unwrap_or(&edge.curve))
                        .ok()
                        .and_then(|c| c.point(0.5 * (edge.interval[0] + edge.interval[1])));
                    // A corner that stays beside a strip that does: that strip's plane cuts this face.
                    let beside = |v: u32| {
                        let cross = gone.across.iter().find(|e| asm.edges.get(**e as usize).is_some_and(|e| e.vertices.contains(&v)))?;
                        efaces.get(cross)?.iter().find(|f| !del.contains(f)).and_then(|f| Side::of(rec, *f))
                    };
                    if a.dist(x) > q * 10.0 {
                        let Some(s) = beside(va) else { return Ok(None) };
                        run.push((a, x, s, None));
                    }
                    run.push((x, y, across, mid));
                    if b.dist(y) > q * 10.0 {
                        let Some(s) = beside(vb) else { return Ok(None) };
                        run.push((y, b, s, None));
                    }
                } else {
                    // The strip that stays, run on: from the corner that stays to the new one, on
                    // the side of the run the corner that stays is on.
                    let stay = if moved.contains_key(&va) { vb } else { va };
                    let across = gone
                        .along
                        .iter()
                        .find(|(e, _)| asm.edges.get(*e as usize).is_some_and(|e| e.vertices.contains(&stay)))
                        .and_then(|(_, f)| Side::of(rec, *f));
                    let Some(across) = across else { return Ok(None) };
                    run.push((a, b, across, None));
                }
                for (x, y, across, mid) in run {
                    if x.dist(y) <= q * 10.0 {
                        continue;
                    }
                    let Some(edge) = meeting(&mut shared, &mut asm, (own, across), x, y, mid, tol)? else { return Ok(None) };
                    // The edge and its corners take over the tolerance of the edge replaced, whose faces
                    // may meet only within that, but at most `2 * tol`: the new edge is on both faces
                    // within `tol`, and a pcurve is proved within half its edge's tolerance, so a very
                    // loose edge can get a tighter one ([`hold_end_vertices`]: not where a corner kept is loose).
                    let was = asm.edges.get(u.edge as usize).map_or(0.0, |e| e.tolerance).min(2.0 * tol);
                    if let Some(e) = asm.edges.get_mut(edge.edge as usize) {
                        e.tolerance = e.tolerance.max(was);
                        for v in e.vertices {
                            if let Some(v) = asm.vertices.get_mut(v as usize) {
                                v.tolerance = v.tolerance.max(was);
                            }
                        }
                    }
                    edges.push(edge);
                }
            }
            if edges.is_empty() {
                return Ok(None);
            }
            loops.push(edges);
        }
        rebuilt.push((fi, AFace { loops, domain: None, ..f }));
        history.push((fi, crate::record::from_face(0, fi, Change::Modified)));
    }
    // A cylinder's old form ends where its old boundary did, and may run the other way round.
    for i in 0..rebuilt.len() {
        let Some((fi, mut face)) = rebuilt.get(i).cloned() else { continue };
        let Some(Side::Cylinder(w)) = Side::of(rec, fi) else { continue };
        circles_on_quarters(&mut asm, &face, &w, q, false);
        // On its frame's quarters, or on arcs of its own where a pcurve is not proved there.
        let form = |asm: &mut Assembly, own: bool| {
            let mut on = face.clone();
            form_on_new_boundary(asm, rec, fi, &mut on, own, Some(tol), size).map(|()| on)
        };
        let made = form(&mut asm, false).or_else(|e| {
            log::debug!("delete_faces: face {fi} on its frame's quarters: {e}");
            form(&mut asm, true)
        });
        match made {
            Ok(on) => face = on,
            Err(e) => {
                // A kept rim round more than half a turn may have its form in other pieces than
                // the wall's: then it goes on the wall's quarters too, and every pcurve of it is
                // made again.
                log::debug!("delete_faces: face {fi} beside its kept circles as they are: {e}");
                let again = circles_on_quarters(&mut asm, &face, &w, q, true);
                let kept = asm.faces.iter_mut().flatten().chain(rebuilt.iter_mut().map(|(_, f)| f));
                for u in kept.flat_map(|f| f.loops.iter_mut().flatten()).filter(|u| again.contains(&u.edge)) {
                    u.given = None;
                }
                form_on_new_boundary(&mut asm, rec, fi, &mut face, false, Some(tol), size)?;
            }
        }
        if let Some((_, slot)) = rebuilt.get_mut(i) {
            *slot = face;
        }
    }
    for f in del {
        if let Some(slot) = asm.faces.get_mut(*f) {
            *slot = None;
        }
    }
    for (fi, face) in rebuilt {
        if let Some(slot) = asm.faces.get_mut(fi) {
            *slot = Some(face);
        }
    }
    hold_end_vertices(&mut asm);
    let finished = asm.finish()?;
    let healed = crate::assemble::body_with_history(finished, &asm, body, history.into_iter().map(|(_, h)| h).collect())?;
    if let Some(failure) = checked_locally(body, &healed)? {
        log::debug!("delete_faces: the healed chamfer run fails its check: {failure}");
        return Ok(None);
    }
    Ok(clear_of_the_rest(&healed)?.then_some(healed))
}

/// Whether the faces run on into the gap pass through no other face of the part (an arm that ends
/// over the chamfer), which the check of the faces themselves does not see. A test that cannot run
/// is no proof, and a part that passes through itself elsewhere is refused too: that crossing
/// would hide a new one. A stop is an error, not an answer.
pub(super) fn clear_of_the_rest(healed: &Body) -> Result<bool> {
    let crossing = crate::watch::under_stop(|| crate::validity::crossing(healed));
    if stopped() {
        return Err(crate::watch::cancelled_error("Delete Face"));
    }
    if let Err(e) = &crossing {
        log::debug!("delete_faces: the chamfer run could not be checked against the rest of the part: {e}");
    }
    Ok(matches!(crossing, Ok(None)))
}

/// The most flat strips a pick of one takes along ([`stranded_strips`]).
const MOST_FLATS: usize = 2;

/// The strips of a chamfer that are left with nothing to close against when strips `del` go: the
/// sets of further faces to take along, the smallest first.
///
/// The curved strips a flat one runs into bend away from the gap, so they go up to the next flat
/// strip each way, which runs on to the new sharp edge. Past an inside corner that one does not
/// meet it either (the wall there runs away from the strip's plane): then it goes too, with the
/// curved ones past it. At most [`MOST_FLATS`] flat strips go along, so that a pick of one does
/// not take a long chamfer off. No flat strip goes along where the picked one runs into it with
/// no curved one between: it closes the gap itself, or the pick is refused.
///
/// Empty where the pick is not strips of a chamfer running one way with others beside them, or a
/// flat one is no narrower than the wall it was cut from: a drafted wall under a straight lip has
/// planes and cones side by side as well.
pub(super) fn stranded_strips(rec: &Brep, del: &BTreeSet<usize>) -> Vec<Vec<usize>> {
    let flat = |f: usize| matches!(surf_of(rec, f), Some(Surf::Plane { .. }));
    // A chamfer round a corner is a cone, or free-form: a round wall or hole is no such strip.
    let bend = |f: usize| matches!(surf_of(rec, f), Some(Surf::Cone { .. }) | None);
    // The faces across the four edges of a strip, in order round it.
    let beside = |f: usize| -> Option<[usize; 4]> {
        let [Loop::Edges { edges }] = &rec.faces.get(f)?.loops[..] else { return None };
        let across = edges.iter().map(|u| faces_of(rec.edges.get(u.edge as usize)?).into_iter().find(|g| *g != f)).collect::<Option<Vec<_>>>()?;
        across.try_into().ok()
    };
    // Whether flat strip `f` is narrower than the wall beside it, where it runs into curved strip
    // `g`: its edge there against the wall's own (the ruling the wall runs into its round at).
    let narrow = |f: usize, g: usize| -> bool {
        let of = |e: &solidcore_record::brep::Edge, f: usize| faces_of(e).contains(&f);
        let length = |e: &solidcore_record::brep::Edge| {
            let [a, b] = e.vertices.map(|v| rec.vertices.get(v as usize).map(|v| Vec3::from(v.point)));
            a.zip(b).map(|(a, b)| a.dist(b))
        };
        rec.edges.iter().filter(|e| of(e, f) && of(e, g)).any(|across| {
            let wall = rec
                .edges
                .iter()
                .filter(|e| !of(e, f) && !of(e, g) && e.vertices.iter().any(|v| across.vertices.contains(v)))
                .filter_map(length)
                .fold(0.0, f64::max);
            length(across).is_some_and(|width| width <= wall)
        })
    };
    // The strip past `f` for one who comes from `from`.
    let next = |from: usize, f: usize| -> Option<usize> {
        let around = beside(f)?;
        let i = around.iter().position(|g| *g == from)?;
        around.get((i + 2) % 4).copied()
    };
    if !del.iter().all(|&f| flat(f) || bend(f)) {
        return Vec::new();
    }
    // Each end of the picked run: the picked strip there, and the one past it.
    let mut ends: Vec<(usize, usize)> = Vec::new();
    for &f in del {
        let Some([a, b, c, d]) = beside(f) else { return Vec::new() };
        let strip = |g: usize| bend(g) || (del.contains(&g) && (flat(f) || flat(g)));
        let run = match (strip(a) || strip(c), strip(b) || strip(d)) {
            (true, false) => [a, c],
            (false, true) => [b, d],
            _ => return Vec::new(),
        };
        if flat(f) && run.iter().any(|&g| bend(g) && !narrow(f, g)) {
            return Vec::new();
        }
        ends.extend(run.into_iter().filter(|g| !del.contains(g)).map(|g| (f, g)));
    }
    // What goes at each end, step by step: the curved strips up to the next flat one; then that
    // one with the curved ones past it, and so on.
    let steps: Vec<Vec<Vec<usize>>> = ends
        .iter()
        .map(|&(mut from, mut f)| {
            let mut taken: Vec<Vec<usize>> = vec![Vec::new()];
            let mut flats = 0;
            while !del.contains(&f) && !taken.iter().flatten().any(|g| *g == f) {
                if flat(f) {
                    flats += 1;
                    if flats > MOST_FLATS || flat(from) {
                        break;
                    }
                    taken.push(Vec::new());
                } else if !bend(f) {
                    break;
                }
                let Some(on) = next(from, f) else { break };
                if let Some(step) = taken.last_mut() {
                    step.push(f);
                }
                (from, f) = (f, on);
            }
            taken
        })
        .collect();
    let first = || steps.iter().filter_map(|s| s.first()).flatten().copied();
    let mut sets: Vec<BTreeSet<usize>> = vec![first().collect()];
    // Further only for one flat strip, or one run of them: where several runs are picked, which
    // of them needs more is not told apart.
    if let [one, other] = &steps[..]
        && del.iter().any(|&f| flat(f))
    {
        for flats in 1..=MOST_FLATS {
            for i in 0..=flats {
                if i < one.len() && flats - i < other.len() {
                    sets.push(one.iter().take(i + 1).chain(other.iter().take(flats - i + 1)).flatten().copied().collect());
                }
            }
        }
    }
    let mut out: Vec<Vec<usize>> = Vec::new();
    for set in sets.into_iter().map(|s| s.into_iter().collect::<Vec<usize>>()) {
        if !set.is_empty() && !out.contains(&set) {
            out.push(set);
        }
    }
    out
}
