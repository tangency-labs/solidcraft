//! [`super::edge_points`] lists a body's edges once for all the `{body, index}` picks on it, where
//! it used to list every edge of the body again for each such pick (#28211). The old function is
//! kept here as the reference: the points, the body kept and the errors are the same, bit for bit
//! and word for word, and the errors come at the same pick.

use std::cell::Cell;

use serde_json::{Value, json};

use super::*;

thread_local! {
    /// Bodies whose edges [`super::edge_points`] listed on this thread.
    pub(super) static EDGE_LISTS: Cell<usize> = const { Cell::new(0) };
    /// Bodies whose edges [`edge_points_before`] listed on this thread.
    static LISTED_BEFORE: Cell<usize> = const { Cell::new(0) };
}

/// [`super::edge_points`] before #28211, word for word but for the counter.
fn edge_points_before(s: &Session, p: &Value, cmd: &str) -> Result<EdgePicks> {
    let a = p.get("edges").and_then(Value::as_array).ok_or_else(|| bad(cmd, "`edges` must be a list"))?;
    if a.is_empty() || a.len() > 1000 {
        return Err(bad(cmd, "select 1…1000 edges"));
    }
    let verb = match cmd {
        "solid.chamfer" => "chamfer",
        "solid.dogbone" => "relieve",
        _ => "round",
    };
    // A fillet or chamfer with tangent propagation blends each picked edge's whole tangent chain,
    // so a pick where edges of one chain meet blends the same edges whichever of them it is
    // (#24659). A variable or spline radius runs from the picked edge on a closed chain, where
    // the edge does matter.
    let chained = matches!(cmd, "solid.fillet" | "solid.chamfer")
        && bool_(p, "tangent_chain").unwrap_or(true)
        && !matches!(str_(p, "type").map(str::to_ascii_lowercase).as_deref(), Some("variable" | "spline"));
    let st = s.model.state();
    // A picked point must lie on an edge (within the distance the kernel re-finds an edge from)
    // of the body the feature names, or of any body: a pick far from every edge would round
    // whichever edge is nearest (#783).
    let given = str_(p, "body");
    let named = given.and_then(|n| st.bodies.iter().position(|b| b.name == n));
    // A pick's own body is the feature's, which keeps one.
    let agrees = |i: usize| -> Result<usize> {
        match given {
            Some(g) if named != Some(i) => {
                let n = st.bodies.get(i).map_or("", |b| b.name.as_str());
                Err(bad(cmd, format!("an edge names `{n}`, but `body` is `{g}`: give one")))
            }
            _ => Ok(i),
        }
    };
    let identity = |i: usize, b: &solidcraft_doc::ModelBody| PickRow {
        body: i,
        name: b.name.clone(),
        frame: solidcraft_doc::IDENTITY,
        inverse: solidcraft_doc::IDENTITY,
    };
    // Mesh bodies have no edges to pick: rounding one is refused later, saying why.
    let local: Vec<PickRow> = st.bodies.iter().enumerate().filter(|(_, b)| !b.body.is_mesh()).map(|(i, b)| identity(i, b)).collect();
    let placed = crate::frames::placed(s);
    // Worked out for the first pick looked up where it was picked.
    let world: std::cell::OnceCell<Vec<PickRow>> = std::cell::OnceCell::new();
    let world_rows = || {
        world.get_or_init(|| {
            let index: std::collections::BTreeMap<&str, usize> = st.bodies.iter().enumerate().map(|(i, b)| (b.definition_name(), i)).collect();
            s.body_frames()
                .iter()
                .filter_map(|(name, own, frame)| {
                    let body = *index.get(own.as_str())?;
                    let inverse = solidcraft_doc::mat_inverse(frame)?;
                    (!st.bodies.get(body)?.body.is_mesh()).then(|| PickRow { body, name: name.clone(), frame: *frame, inverse })
                })
                .collect()
        })
    };
    // Per body, worked out once.
    let mut shapes: std::collections::BTreeMap<usize, EdgeShape> = std::collections::BTreeMap::new();
    let shape_of = |i: usize, shapes: &mut std::collections::BTreeMap<usize, EdgeShape>| {
        if shapes.contains_key(&i) {
            return;
        }
        let Some(b) = st.bodies.get(i) else { return };
        let size = b.body.size();
        // Use the display mesh (chord tolerance + DISPLAY_ANGLE) that viewport picking and the
        // Fillet/Chamfer dialogs read, so small curved blends keep their interior arc points.
        let m = b.mesh();
        let shape = if !m.edges.is_empty() || !m.triangles.is_empty() {
            // The display mesh flags seams (a smooth surface meeting itself, as down the side
            // of a cylinder) and edges where faces meet tangentially, neither of which is meant
            // by a pick.
            Some((
                size,
                Vec::new(),
                m.seams.iter().zip(&m.smooth_edges).map(|(s, t)| *s || *t).chain(m.seams.iter().skip(m.smooth_edges.len()).copied()).collect(),
                Some(m),
            ))
        } else {
            let tol = (size * 2e-3).max(1e-3);
            b.body.edge_polylines(tol).ok().map(|edges| (size, edges, Vec::new(), None))
        };
        if let Some(shape) = shape {
            shapes.insert(i, shape);
        }
    };
    let mut out = Vec::new();
    // Per pick: the body it was found on, where it was picked, and how far from that body's edge.
    let mut found: Vec<(usize, String, Vec3, Vec3, f64)> = Vec::new();
    let mut seen: Vec<Vec3> = Vec::new();
    for (entry, e) in a.iter().enumerate() {
        let pt = match edge_ref_form(e).map_err(|why| bad(cmd, why))? {
            EdgeRefForm::Point(pt) => pt,
            EdgeRefForm::Index { body, index } => {
                let idx = index as usize;
                let b = st.body(body).ok_or_else(|| bad(cmd, format!("no body `{body}`")))?;
                let tol = (b.body.size() * 2e-3).max(1e-3);
                LISTED_BEFORE.with(|n| n.set(n.get() + 1));
                let edges = b.body.edges(tol)?;
                let mid = edges.get(idx).ok_or_else(|| bad(cmd, format!("{body} has no edge {idx}")))?.mid;
                if let Some(i) = st.bodies.iter().position(|m| m.name == b.name) {
                    found.push((agrees(i)?, b.name.clone(), mid, mid, 0.0));
                }
                out.push(mid);
                continue;
            }
        };
        // The nth pick seen at this point is the nth remembered there.
        let nth = seen.iter().filter(|q| **q == pt).count();
        seen.push(pt);
        let picked = crate::frames::picked_world(pt, nth).filter(|_| placed);
        let shown = picked.unwrap_or(pt);
        let own = match e.get("body").and_then(Value::as_str) {
            Some(n) => Some(agrees(st.bodies.iter().position(|b| b.name == n).ok_or_else(|| bad(cmd, format!("no body `{n}`")))?)?),
            None => named,
        };
        // Named: on that body only, in its frame. Else where it was picked, on every placed body;
        // a command run by another without the world point, or a design with no placement to look
        // through, sees the bodies in their own frames.
        let (w, rows): (Vec3, Vec<&PickRow>) = match (own, picked) {
            (Some(i), _) => (pt, local.iter().filter(|r| r.body == i).collect()),
            (None, Some(w)) if !world_rows().is_empty() => (w, world_rows().iter().collect()),
            _ => (pt, local.iter().collect()),
        };
        let q_of = |r: &PickRow| {
            let q = solidcraft_doc::apply_point(&r.inverse, w);
            (q.x.is_finite() && q.y.is_finite() && q.z.is_finite()).then_some(q)
        };
        // Only bodies whose box (grown by the reach) holds the pick: an edge lies in its body's box.
        let culled: Vec<(usize, Vec3)> = rows
            .iter()
            .enumerate()
            .filter_map(|(k, r)| {
                let b = st.bodies.get(r.body)?;
                let q = q_of(r)?;
                b.outline_bounds().inflated(edge_reach(b.body.size())).contains(q).then_some((k, q))
            })
            .collect();
        for (k, _) in &culled {
            if let Some(r) = rows.get(*k) {
                shape_of(r.body, &mut shapes);
            }
        }
        let mut hits: Vec<RowHit> = Vec::new();
        for (k, q) in culled {
            let Some(r) = rows.get(k) else { continue };
            let (Some((size, listed, seams, mesh)), Some(b)) = (shapes.get(&r.body), st.bodies.get(r.body)) else { continue };
            // The display mesh's polylines, else the body's own edge list.
            let edges = mesh.as_ref().map_or(listed, |m| &m.edges);
            let chord = (size * 2e-3).max(1e-3);
            let mut near = Vec::new();
            let mut candidates = Vec::new();
            for (i, points) in edges.iter().enumerate() {
                let d = polyline_dist(points, q);
                if d <= edge_reach(*size) {
                    // Where two faces meet tangentially (a flat wall running into a round one)
                    // there is nothing to blend, so nobody means the edge by the pick (#12215).
                    // Decided only for the edges near the pick: it reads the faces' normals.
                    let seam =
                        seams.get(i).copied().unwrap_or(false) || mesh.as_ref().is_some_and(|m| m.tangent_join(i, solidcraft_geom::TANGENT_CHAIN));
                    near.push((i, d, seam, leaving(points, q)));
                    candidates.push((i, d, seam));
                }
            }
            if near.is_empty() {
                continue;
            }
            // Seams count only where nothing else is near.
            let edge_like = candidates.iter().any(|(_, _, seam)| !seam);
            let candidates: Vec<(usize, f64)> = candidates.into_iter().filter(|(_, _, seam)| !edge_like || !seam).map(|(i, d, _)| (i, d)).collect();
            let near_poly = near.iter().map(|(_, d, ..)| *d).fold(f64::INFINITY, f64::min);
            let polyline = candidates.iter().map(|(_, d)| *d).fold(f64::INFINITY, f64::min);
            let foot_limit = if polyline.is_finite() { polyline.max(near_poly) } else { near_poly } + 2.0 * chord + 1e-3;
            let mut foots: std::collections::BTreeMap<usize, (f64, Vec3)> = std::collections::BTreeMap::new();
            for &(i, d, ..) in &near {
                if d <= foot_limit
                    && let Some(foot) = edge_foot(&b.body, i, q)
                {
                    foots.insert(i, foot);
                }
            }
            // Refine near-pick distances to the exact curves so a small or shallow curved edge
            // isn't tied with an adjacent tangent edge by chord sag.
            let near = near.into_iter().map(|(i, d, seam, dir)| (foots.get(&i).map_or(d, |(exact, _)| *exact), seam, dir, i)).collect();
            let (d, edge) = candidates
                .iter()
                .filter(|(_, d)| *d <= polyline + 2.0 * chord)
                .map(|(i, d)| (foots.get(i).map_or(*d, |(_, foot)| solidcraft_doc::apply_point(&r.frame, *foot).dist(w)), *i))
                .fold((f64::INFINITY, None), |best, (d, i)| if d < best.0 { (d, Some(i)) } else { best });
            hits.push(RowHit { row: k, q, d, edge, edge_like, near });
        }
        if hits.is_empty() {
            if rows.is_empty() {
                out.push(pt);
                continue;
            }
            // How far the nearest edge is, on every body the pick was looked up on.
            let mut nearest = f64::INFINITY;
            for r in &rows {
                let Some(q) = q_of(r) else { continue };
                shape_of(r.body, &mut shapes);
                let Some((_, listed, _, mesh)) = shapes.get(&r.body) else { continue };
                let edges = mesh.as_ref().map_or(listed, |m| &m.edges);
                nearest = edges.iter().map(|points| polyline_dist(points, q)).fold(nearest, f64::min);
            }
            let far = if nearest.is_finite() { format!("the nearest edge is {nearest:.3} mm away") } else { "there is no edge".to_string() };
            // In a long list, which entry it is (#26245): the point alone leaves it to be found.
            let which = if a.len() > 1 { format!("edge pick {} of {}: ", entry + 1, a.len()) } else { String::new() };
            return Err(bad(cmd, format!("{which}no edge at [{}, {}, {}]: {far}", shown.x, shown.y, shown.z)));
        }
        // A body with only a seam there has no edge to blend, where another body has one.
        if hits.iter().any(|h| h.edge_like) {
            hits.retain(|h| h.edge_like);
        }
        // Bodies with an edge as near as the nearest one's: the pick is on both. A pick off its
        // curve by e widens the window to about 2e. The same body placed twice, at the same
        // edge or point of its frame, is one edge.
        let d_min = hits.iter().map(|h| h.d).fold(f64::INFINITY, f64::min);
        let mut groups: Vec<&RowHit> = Vec::new();
        for h in hits.iter().filter(|h| h.d <= 2.0 * d_min + 1e-3) {
            let Some(r) = rows.get(h.row) else { continue };
            let size = shapes.get(&r.body).map_or(1.0, |(size, _, _, _)| *size);
            let same = |g: &&RowHit| {
                rows.get(g.row).is_some_and(|o| o.body == r.body) && ((g.edge.is_some() && g.edge == h.edge) || g.q.dist(h.q) <= 1e-6 * size.max(1.0))
            };
            if !groups.iter().any(same) {
                groups.push(h);
            }
        }
        if groups.len() > 1 {
            let names: Vec<String> = groups.iter().filter_map(|g| rows.get(g.row).map(|r| r.name.clone())).collect();
            let hidden: String = names.iter().filter(|n| !s.body_visible(n)).map(|n| format!(" ({n} is hidden)")).collect();
            return Err(bad(
                cmd,
                format!(
                    "[{}, {}, {}] lies on edges of {} bodies, {}: name the one to {verb} with `body`{hidden}",
                    shown.x,
                    shown.y,
                    shown.z,
                    names.len(),
                    and_list(&names, NAMED_BODIES)
                ),
            ));
        }
        let Some(hit) = hits.iter().filter(|h| h.d <= d_min).chain(hits.iter()).next() else { continue };
        let Some(row) = rows.get(hit.row) else { continue };
        // A point where several edges meet (a corner) is ambiguous: the kernel would round one of
        // them, picked silently (#5173). Edges that carry straight on through the point (the two
        // halves of a circle) are one edge to whoever picked it, and seams and tangent joins don't
        // count. Directions come from the polylines' end chords, which lean off a curve's
        // tangent: within about 45° of opposite counts as carrying on (edges at a real corner are
        // far from opposite). The pieces a seam splits one edge into are one edge, decided from
        // the exact record ([`solidcraft_doc::ModelBody::whole_edge`]): on a large body a short
        // piece is a single chord, which can lean far from the curve's tangent (#24659).
        let nearest = hit.near.iter().map(|(d, ..)| *d).fold(f64::INFINITY, f64::min);
        let mut meeting: Vec<Option<Vec3>> = Vec::new();
        let mut wholes: Vec<Vec<usize>> = Vec::new();
        for (_, _, dir, i) in hit.near.iter().filter(|(d, seam, ..)| !seam && *d <= nearest + 1e-3) {
            if wholes.iter().any(|w| w.contains(i)) {
                continue;
            }
            wholes.push(st.bodies.get(row.body).map_or_else(|| vec![*i], |b| b.whole_edge(*i)));
            meeting.push(*dir);
        }
        let mut chains = 0usize;
        while let Some(dir) = meeting.pop() {
            chains += 1;
            if let Some(dir) = dir
                && let Some(j) = meeting.iter().position(|o| o.is_some_and(|other| other.dot(dir) < -0.7))
            {
                meeting.swap_remove(j);
            }
        }
        // Edges of one tangent chain meeting there, the chain rounded whole, are one pick: as where
        // a sliver edge a fraction of a micrometre long sits in a spline rim, its middle (all an
        // app can record for it) within the pick's reach of both its ends (T-4536).
        let in_one_chain = || st.bodies.get(row.body).is_some_and(|b| one_tangent_chain(b, hit.q, &wholes.concat()));
        if chains > 1 && !(chained && in_one_chain()) {
            return Err(bad(
                cmd,
                format!("[{}, {}, {}] is where {chains} edges meet: give a point along one edge, such as its midpoint", shown.x, shown.y, shown.z),
            ));
        }
        found.push((row.body, row.name.clone(), hit.q, shown, hit.d));
        out.push(hit.q);
    }
    if given.is_some() {
        return Ok(EdgePicks { points: out, body: given.map(str::to_string) });
    }
    let mut bodies: Vec<(usize, String)> = Vec::new();
    for (i, name, ..) in &found {
        if !bodies.iter().any(|(b, _)| b == i) {
            bodies.push((*i, name.clone()));
        }
    }
    let body = match bodies.as_slice() {
        // One body of several: the feature keeps it, so the model never looks the edges up on
        // another body that has one in the same place in its own frame.
        [(i, _)] => st.bodies.get(*i).filter(|_| local.len() > 1).map(|b| b.name.clone()),
        [] => None,
        _ => {
            // Several: each edge is looked up on its own when the model is built, on whichever
            // body has an edge there in its own frame, so another body's edge there is refused.
            for (i, _, q, shown, d) in &found {
                for other in local.iter().filter(|r| r.body != *i) {
                    let Some(b) = st.bodies.get(other.body) else { continue };
                    let reach = edge_reach(b.body.size());
                    if !b.outline_bounds().inflated(reach).contains(*q) {
                        continue;
                    }
                    shape_of(other.body, &mut shapes);
                    let Some((size, listed, seams, mesh)) = shapes.get(&other.body) else { continue };
                    let edges = mesh.as_ref().map_or(listed, |m| &m.edges);
                    // The exact curve is no nearer than the polyline less its chord tolerance.
                    let chord = (size * 2e-3).max(1e-3);
                    let ghost = edges.iter().enumerate().filter(|(k, _)| !seams.get(*k).copied().unwrap_or(false)).any(|(k, points)| {
                        let poly = polyline_dist(points, *q);
                        poly <= reach && poly - chord <= 2.0 * d + 1e-3 && edge_foot(&b.body, k, *q).map_or(poly, |(d, _)| d) <= 2.0 * d + 1e-3
                    });
                    if ghost {
                        let names: Vec<String> = bodies.iter().map(|(_, n)| n.clone()).collect();
                        return Err(bad(
                            cmd,
                            format!(
                                "the picks lie on {} bodies, {}, and at [{}, {}, {}] {} has an edge in the same place in its own component: {verb} each body in a command of its own, naming it with `body`",
                                names.len(),
                                and_list(&names, NAMED_BODIES),
                                shown.x,
                                shown.y,
                                shown.z,
                                b.name
                            ),
                        ));
                    }
                }
            }
            None
        }
    };
    Ok(EdgePicks { points: out, body })
}

fn run(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"))
}

/// A block with one upright edge rounded, and a cylinder apart from it.
fn two_bodies() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "corner": [0, 0, 0], "body_name": "Block"}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 5]], "radius": 2}));
    run(&mut s, "solid.cylinder", json!({"base": [100, 0, 0], "radius": 5, "height": 10, "operation": "new", "body_name": "Rod"}));
    s
}

/// The points as bits and the body kept, or the error as written.
type Picked = std::result::Result<(Vec<[u64; 3]>, Option<String>), String>;

fn picked(r: Result<EdgePicks>) -> Picked {
    r.map(|p| (p.points.iter().map(|q| [q.x.to_bits(), q.y.to_bits(), q.z.to_bits()]).collect(), p.body)).map_err(|e| e.to_string())
}

/// Both versions on `p`: (bodies listed before, bodies listed now, the result). Panics unless they
/// give the same.
fn same(s: &Session, p: &Value, cmd: &str) -> (usize, usize, Picked) {
    LISTED_BEFORE.with(|n| n.set(0));
    let old = picked(edge_points_before(s, p, cmd));
    let before = LISTED_BEFORE.with(Cell::get);
    EDGE_LISTS.with(|n| n.set(0));
    let new = picked(super::edge_points(s, p, cmd));
    let after = EDGE_LISTS.with(Cell::get);
    assert_eq!(old, new, "{cmd} {p}");
    (before, after, new)
}

fn index(body: &str, index: u64) -> Value {
    json!({"body": body, "index": index})
}

fn fillet(picks: Vec<Value>) -> Value {
    json!({"edges": Value::Array(picks), "radius": 1})
}

/// Each body's edge midpoints, as the model lists them.
fn midpoints(s: &Session, body: &str) -> Vec<Vec3> {
    let st = s.model.state();
    let b = st.body(body).unwrap_or_else(|| panic!("no {body}"));
    let tol = (b.body.size() * 2e-3).max(1e-3);
    b.body.edges(tol).unwrap_or_else(|e| panic!("{body}: {e}")).into_iter().map(|e| e.mid).collect()
}

/// Fixed-seed numbers in [0, 1).
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(0x5851_F42D_4C95_7F2D).wrapping_add(0x1405_7B7E_F767_814F);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }

    fn below(&mut self, n: usize) -> usize {
        ((self.next() * n as f64) as usize).min(n.saturating_sub(1))
    }
}

#[test]
fn a_body_s_edges_are_listed_once_for_all_its_index_picks() {
    let s = two_bodies();
    let picks = (0..6).map(|i| index("Block", i)).chain((0..2).map(|i| index("Rod", i))).chain([index("Block", 2)]).collect();
    let (before, after, out) = same(&s, &fillet(picks), "solid.fillet");
    let (points, body) = out.unwrap_or_else(|e| panic!("{e}"));
    assert_eq!((points.len(), body), (9, None));
    assert_eq!(points.get(2), points.get(8), "the same edge twice is the same point");
    assert_eq!((before, after), (9, 2));
}

#[test]
fn many_picks_on_one_body_list_it_once() {
    let s = two_bodies();
    let edges = midpoints(&s, "Block").len() as u64;
    assert!(edges > 12, "the round adds edges to the block's 12: {edges}");
    let picks = (0..40).map(|i| index("Block", i % edges)).collect();
    let (before, after, out) = same(&s, &fillet(picks), "solid.chamfer");
    assert!(out.is_ok(), "{out:?}");
    assert_eq!((before, after), (40, 1));
    assert!(before >= 20 * after);
}

#[test]
fn errors_come_at_the_same_pick() {
    let s = two_bodies();
    let cases: Vec<(Value, &str)> = vec![
        (fillet(vec![index("Ghost", 0)]), "no body `Ghost`"),
        (fillet(vec![index("Block", 0), index("Block", 999)]), "Block has no edge 999"),
        (fillet(vec![index("Block", 0), index("Block", u64::MAX)]), "has no edge"),
        (fillet(vec![index("Block", 0), json!("bad"), index("Rod", 0)]), "an edge is a point"),
        (fillet(vec![index("Block", 0), json!({"body": "Block", "index": -1})]), "edge `index` must be a number"),
        (fillet(vec![index("Block", 1), json!([500, 500, 500]), index("Block", 2)]), "edge pick 2 of 3: no edge at [500, 500, 500]"),
        (json!({"edges": [index("Block", 0), index("Rod", 0)], "radius": 1, "body": "Rod"}), "but `body` is `Rod`"),
        (json!({"edges": vec![index("Block", 0); 1001], "radius": 1}), "select 1…1000 edges"),
        (json!({"edges": [], "radius": 1}), "select 1…1000 edges"),
    ];
    for (p, says) in cases {
        let (_, _, out) = same(&s, &p, "solid.fillet");
        let Err(e) = out else { panic!("{p}: taken") };
        assert!(e.contains(says), "{p}: {e}");
    }
    // The pick that names no edge stops the command before a later body is listed.
    let (before, after, _) = same(&s, &fillet(vec![index("Block", 0), index("Block", 999), index("Rod", 0)]), "solid.fillet");
    assert_eq!((before, after), (2, 1));
}

#[test]
fn random_picks_give_the_same_points_body_and_errors() {
    let s = two_bodies();
    let (block, rod) = (midpoints(&s, "Block"), midpoints(&s, "Rod"));
    let mut points = [block.as_slice(), rod.as_slice()].concat();
    // A corner, where three edges meet, and a point far from every edge.
    points.extend([Vec3::new(40.0, 30.0, 10.0), Vec3::new(500.0, 500.0, 500.0)]);
    let mut rng = Lcg(28211);
    let mut taken = 0;
    for case in 0..200 {
        // Mostly picks that stand, so that points are compared too; an index one past a body's last
        // edge, and the other kinds of wrong pick, now and then.
        let count = 1 + rng.below(6);
        let picks: Vec<Value> = (0..count)
            .map(|_| match rng.below(40) {
                0 => json!("bad"),
                1 => json!({"body": "Block", "index": -1}),
                2 => index("Ghost", 0),
                3..=14 => {
                    let q = points.get(rng.below(points.len())).copied().unwrap_or_default();
                    if rng.next() < 0.5 { json!([q.x, q.y, q.z]) } else { json!({"point": [q.x, q.y, q.z]}) }
                }
                15..=29 => index("Block", rng.below(block.len() + 1) as u64),
                _ => index("Rod", rng.below(rod.len() + 1) as u64),
            })
            .collect();
        let mut p = fillet(picks);
        match rng.below(6) {
            0 => p["body"] = json!("Block"),
            1 => p["body"] = json!("Rod"),
            _ => {}
        }
        let cmd = ["solid.fillet", "solid.chamfer", "solid.dogbone"].get(rng.below(3)).copied().unwrap_or("solid.fillet");
        let (before, after, out) = same(&s, &p, cmd);
        assert!(after <= before.min(2), "case {case}: {before} {after}");
        taken += usize::from(out.is_ok());
    }
    assert!(taken > 20, "too few cases taken to compare their points: {taken}");
}

#[test]
#[ignore = "bench: prints the bodies whose edges were listed before and after"]
fn bench_fillet_edge_index_counts() {
    let s = two_bodies();
    let edges = midpoints(&s, "Block").len() as u64;
    let scenarios: Vec<(&str, Vec<Value>)> = vec![
        ("8 edges of one body", (0..8).map(|i| index("Block", i)).collect()),
        ("every edge of one body", (0..edges).map(|i| index("Block", i)).collect()),
        ("100 picks on one body", (0..100).map(|i| index("Block", i % edges)).collect()),
        ("1000 picks on one body", (0..1000).map(|i| index("Block", i % edges)).collect()),
        ("50 picks on each of two bodies", (0..100).map(|i| if i % 2 == 0 { index("Block", i % edges) } else { index("Rod", i % 2) }).collect()),
    ];
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    for (what, picks) in scenarios {
        let (before, after, out) = same(&s, &fillet(picks), "solid.fillet");
        assert!(out.is_ok(), "{what}: {out:?}");
        println!("| {what}: bodies' edges listed | {before} | {after} | {:.1}x |", before as f64 / after.max(1) as f64);
    }
}
