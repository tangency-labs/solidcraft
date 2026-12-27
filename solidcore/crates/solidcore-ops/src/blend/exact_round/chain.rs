//! Constant rounds, and chamfers ([`super::rim`]), along a tangent chain of lines and arcs round
//! a plane cap, put into the body's
//! record from the kernel's closed forms ([`solidcore::blend::exact_round::chain`]): each
//! link's round (a cylinder along a line, a torus along an arc) between the sections at its
//! vertices, the cap and each side face cut back to the round's contact curves, each seam
//! between two side faces cut back to the side's contact, an open chain's end planes taking the
//! end sections. Nothing is traced, intersected or stitched; every face, edge and vertex the
//! rounds leave keeps its place in the input, so the kernel's attributes carry over to it.
//!
//! [`try_chain`] runs ahead of every other way a blend is built (the owner's ask: the easy cases
//! fast, everything else as robust as before): which rounds these are is read off the body
//! before anything is copied, and where they are not of the class, do not leave the rest of the
//! body clear ([`chain::clear_of_the_rest`]) or do not finish, the blend goes on as before, the
//! body untouched. Every number is the kernel's; this module only puts the record together.

use super::touch::Touch;
use super::{left, on_kernel, read, Input, Made, Rounded};
use solidcore::blend::exact_round::chain::{
    self, Chain, ChainEnd, ChainLink, ChainRound, ChainSize, EdgeShape, FaceShape,
};
use solidcore::blend::exact_round::rim::RimSize;
use solidcore::blend::exact_round::{rim::near, touch, V3};
use solidcore::eval as k;
use solidcore::topology::{EdgeId, FaceId};
use solidcore::{Brep, Kernel};
use solidcore_convert::{record_curve, record_surface};
use solidcore_record::brep::{
    self as r, Curve2, Edge, Face, Loop, OrientedEdge, OrientedFace, Shell, Vertex,
};

fn idx(n: usize) -> Option<u32> {
    u32::try_from(n).ok()
}

/// A use's pcurve for the kernel to make ([`Rounded::bare`]).
fn bare_pcurve() -> Curve2 {
    Curve2::Spline {
        knots: vec![0.0, 0.0, 1.0, 1.0],
        points: vec![[0.0, 0.0], [1.0, 0.0]],
    }
}

fn rc(c: k::Curve) -> Option<r::Curve> {
    record_curve(c).ok()
}

/// The use of `edge` in `face`'s loops: (loop, position, forward); `None` unless there is one.
fn use_in(rec: &r::Brep, face: u32, edge: u32) -> Option<(usize, usize, bool)> {
    let mut found = None;
    for (li, l) in rec.faces.get(face as usize)?.loops.iter().enumerate() {
        if let Loop::Edges { edges } = l {
            for (p, u) in edges.iter().enumerate() {
                if u.edge == edge {
                    if found.is_some() {
                        return None;
                    }
                    found = Some((li, p, u.forward));
                }
            }
        }
    }
    found
}

/// The face across `faces` from `face`, where `face` is one of them.
fn other_face(faces: [u32; 2], face: u32) -> Option<u32> {
    match faces {
        [a, b] if a == face => Some(b),
        [a, b] if b == face => Some(a),
        _ => None,
    }
}

/// The far vertex of `edge` from `v`.
fn far_vertex(rec: &r::Brep, edge: u32, v: u32) -> Option<u32> {
    let [s, t] = rec.edges.get(edge as usize)?.vertices;
    match (s == v, t == v) {
        (true, false) => Some(t),
        (false, true) => Some(s),
        _ => None,
    }
}

fn is_line(rec: &r::Brep, edge: u32) -> bool {
    rec.edges
        .get(edge as usize)
        .is_some_and(|e| matches!(e.curve, r::Curve::Line { .. }) && e.nurbs.is_none())
}

/// Moves `edge`'s end at vertex `from` to `to`: a line between its vertices' points, its uses'
/// pcurves left for the kernel.
fn move_line_end(out: &mut r::Brep, edge: u32, from: u32, to: u32) -> Option<()> {
    let ends = out.edges.get(edge as usize)?.vertices;
    let new = ends.map(|v| if v == from { to } else { v });
    let (s, t) = (
        out.vertices.get(new[0] as usize)?.point,
        out.vertices.get(new[1] as usize)?.point,
    );
    let e = out.edges.get_mut(edge as usize)?;
    e.tolerance = e
        .tolerance
        .max(solidcore::blend::exact_round::made_tolerance(out.tolerance));
    e.vertices = new;
    e.curve = r::Curve::Line { start: s, end: t };
    e.interval = [0.0, 1.0];
    for f in &mut out.faces {
        for l in &mut f.loops {
            if let Loop::Edges { edges } = l {
                for u in edges.iter_mut().filter(|u| u.edge == edge) {
                    u.pcurve = bare_pcurve();
                }
            }
        }
    }
    Some(())
}

/// Puts `new` into `face`'s loop between `a` and `b` (adjacent there), running from a's end
/// to b's.
fn insert_between(out: &mut r::Brep, face: u32, a: u32, b: u32, new: u32) -> Option<()> {
    for l in &mut out.faces.get_mut(face as usize)?.loops {
        let Loop::Edges { edges: uses } = l else {
            continue;
        };
        let n = uses.len();
        for p in 0..n {
            let (cur, next) = (uses.get(p)?.edge, uses.get((p + 1) % n)?.edge);
            if [cur, next] == [a, b] || [cur, next] == [b, a] {
                uses.insert(
                    p + 1,
                    OrientedEdge {
                        edge: new,
                        forward: cur == a,
                        pcurve: bare_pcurve(),
                    },
                );
                return Some(());
            }
        }
    }
    None
}

/// The one face every edge of `edges` lies on.
fn common_face(input: &Input<'_>, edges: &[u32]) -> Option<u32> {
    let first = input.faces_of(*edges.first()?)?;
    first.into_iter().find(|&f| {
        edges
            .iter()
            .all(|&e| input.faces_of(e).is_some_and(|fs| fs.contains(&f)))
    })
}

/// `edges` as a round's tangent chain along the cap, or `None` where an edge of `cap` they
/// were not asked with runs on from them tangentially.
fn tangent_chain_on(input: &Input<'_>, cap: u32, edges: &[u32]) -> Option<Vec<u32>> {
    // exactly the edges asked: an edge of the cap that runs on smoothly from one of them and
    // was not asked (a round's arc running on into a sharp upright edge) would be rounded too,
    // so such a chain goes the general way, which ends the round there
    for &e in edges {
        for v in input.rec.edges.get(e as usize)?.vertices {
            let p = input.point(v)?;
            for &g in input.at_vertex.get(v as usize)? {
                if edges.contains(&g) || !input.faces_of(g).is_some_and(|fs| fs.contains(&cap)) {
                    continue;
                }
                let (Some(Some(ce)), Some(Some(cg))) =
                    (input.curves.get(e as usize), input.curves.get(g as usize))
                else {
                    continue;
                };
                if chain::run_on(ce, cg, p) {
                    return None;
                }
            }
        }
    }
    Some(edges.to_vec())
}

/// One link as the chain runs it.
struct Link {
    edge: u32,
    side: u32,
    from: u32,
    to: u32,
    /// The edge's record runs against the chain.
    reversed: bool,
}

/// An open chain's end at vertex `v` of its edge `e`: three edges there, `e`, one on the cap
/// (`on_cap`) and one on the side (`on_side`), both lines on a third face.
struct Open {
    face: u32,
    on_cap: u32,
    on_side: u32,
}

fn open_end(input: &Input<'_>, e: u32, v: u32, cap: u32, side: u32) -> Option<Open> {
    let here = input.at_vertex.get(v as usize)?;
    if here.len() != 3 {
        return None;
    }
    let (mut on_cap, mut on_side, mut face) = (None, None, None);
    for &g in here.iter().filter(|&&g| g != e) {
        let fs = input.faces_of(g)?;
        let (slot, other) = if fs.contains(&cap) {
            (&mut on_cap, other_face(fs, cap)?)
        } else if fs.contains(&side) {
            (&mut on_side, other_face(fs, side)?)
        } else {
            return None;
        };
        if !is_line(input.rec, g) || face.is_some_and(|f| f != other) {
            return None;
        }
        face = Some(other);
        *slot = Some(g);
    }
    Some(Open {
        face: face?,
        on_cap: on_cap?,
        on_side: on_side?,
    })
}

/// Whether the chamfers along `links` have their first size on `cap` (where `first`, one face for
/// each of `picked`, names none, they have); `None` where one names another face than its two, or
/// where they are not the same all along.
fn first_on_cap(links: &[Link], cap: u32, picked: &[u32], first: &[Option<u32>]) -> Option<bool> {
    let mut on_cap = None;
    for l in links {
        let at = picked.iter().position(|e| *e == l.edge)?;
        let here = match first.get(at).copied().flatten() {
            Some(f) if f == l.side => false,
            Some(f) if f != cap => return None,
            _ => true,
        };
        if on_cap.is_some_and(|was| was != here) {
            return None;
        }
        on_cap = Some(here);
    }
    on_cap
}

/// A whole rim's blend beside a chain on its cap: the disc its contact there bounds, which holds
/// all of the blend seen along the cap's normal.
struct Beside {
    contact: u32,
    centre: V3,
    radius: f64,
    /// The edges of the blend's face, the contact among them.
    edges: Vec<u32>,
}

/// The blend whose face is `face` as [`Beside`] the chain on `cap`; `None` where it is no whole
/// rim's with a contact there, or reaches farther out along the cap than that contact.
fn beside(input: &Input<'_>, cap: u32, face: u32) -> Option<Beside> {
    let mut edges = Vec::new();
    for l in &input.rec.faces.get(face as usize)?.loops {
        let Loop::Edges { edges: uses } = l else {
            return None;
        };
        edges.extend(uses.iter().map(|u| u.edge));
    }
    edges.sort_unstable();
    edges.dedup();
    let (mut on_cap, mut widest_other) = (None, 0.0f64);
    for &e in &edges {
        let [s, t] = input.rec.edges.get(e as usize)?.vertices;
        if s != t {
            continue;
        }
        let k::Curve::Circle { frame, radius } = input.curves.get(e as usize)?.as_ref()? else {
            return None;
        };
        if input.faces_of(e)?.contains(&cap) {
            if on_cap.replace((e, frame.origin, *radius)).is_some() {
                return None;
            }
        } else {
            widest_other = widest_other.max(*radius);
        }
    }
    let (contact, centre, radius) = on_cap?;
    (radius > widest_other && widest_other > 0.0).then_some(Beside {
        contact,
        centre,
        radius,
        edges,
    })
}

/// Edge `e` as the kernel's room checks read it.
fn shape<'a>(input: &'a Input<'_>, e: usize) -> Option<EdgeShape<'a>> {
    let edge = input.rec.edges.get(e)?;
    Some(EdgeShape {
        curve: input.curves.get(e)?.as_ref()?,
        form: input.forms.get(e).and_then(Option::as_ref),
        interval: edge.interval,
        vertices: edge.vertices,
    })
}

/// The record with the tangent chain through the edges `picked` (record indices) blended with
/// `size`, a chamfer's first along each edge's face of `first` ([`first_on_cap`]), or `None`
/// where they are not such a chain or the blends have no room. `strips` are the faces of blends
/// already in the record: where a whole rim's touches the chain's on the cap, the touch goes to
/// `touches`, and the record is only whole once it is split there ([`super::touch::split`]).
#[allow(clippy::too_many_lines)]
pub(super) fn round_chain(
    input: &Input<'_>,
    picked: &[u32],
    size: RimSize,
    first: &[Option<u32>],
    strips: &[u32],
    touches: &mut Vec<Touch>,
) -> Option<Rounded> {
    let rec = input.rec;
    let cap = common_face(input, picked)?;
    let edges = tangent_chain_on(input, cap, picked)?;
    // the chain: from an end (a vertex one edge meets) or anywhere on a loop
    let mut at: std::collections::BTreeMap<u32, Vec<u32>> = std::collections::BTreeMap::new();
    for &e in &edges {
        let [s, t] = rec.edges.get(e as usize)?.vertices;
        if s == t {
            return None;
        }
        at.entry(s).or_default().push(e);
        at.entry(t).or_default().push(e);
    }
    if at.values().any(|l| l.len() > 2) {
        return None;
    }
    let ends: Vec<u32> = at
        .iter()
        .filter(|(_, l)| l.len() == 1)
        .map(|(v, _)| *v)
        .collect();
    // a closed chain only: an open chain's ends meet the rounds and faces beside them in
    // corners that later edits (Delete Face rebuilding a later round's corner) read as the
    // sessions build them, so an open chain goes the general way as before
    let closed = ends.is_empty();
    if !closed {
        return None;
    }
    let start = if closed {
        rec.edges.get(*edges.first()? as usize)?.vertices[0]
    } else {
        *ends.first()?
    };
    let mut links: Vec<Link> = Vec::new();
    let (mut v, mut prev) = (start, None);
    for _ in 0..edges.len() {
        let e = *at.get(&v)?.iter().find(|&&e| Some(e) != prev)?;
        let to = far_vertex(rec, e, v)?;
        let reversed = rec.edges.get(e as usize)?.vertices[0] != v;
        links.push(Link {
            edge: e,
            side: other_face(input.faces_of(e)?, cap)?,
            from: v,
            to,
            reversed,
        });
        prev = Some(e);
        v = to;
    }
    if links.len() != edges.len() || (closed && v != start) {
        return None;
    }
    let on_cap = first_on_cap(&links, cap, picked, first)?;
    let chain_size = match size {
        RimSize::Round(r) => ChainSize::Round(r),
        RimSize::Chamfer(size) => ChainSize::Chamfer { size, on_cap },
        RimSize::Curvature(_) => return None,
    };
    let [back, deep] = chain_size.setbacks()?;
    // what the kernel reads: each link, each seam's far end, each open end
    let surface = |f: u32| input.surfaces.get(f as usize)?.as_ref();
    let net = |f: u32| input.nets.get(f as usize).and_then(Option::as_ref);
    let outward = |f: u32| input.outward.get(f as usize).copied();
    let mut chain_links = Vec::new();
    for l in &links {
        let (_, _, fwd) = use_in(rec, cap, l.edge)?;
        chain_links.push(ChainLink {
            from: input.point(l.from)?,
            to: input.point(l.to)?,
            curve: input.curves.get(l.edge as usize)?.as_ref()?,
            form: input.forms.get(l.edge as usize).and_then(Option::as_ref),
            side: surface(l.side)?,
            side_net: net(l.side),
            side_outward: outward(l.side)?,
            cap_along: fwd != l.reversed,
        });
    }
    // seam vertices: every link's start on a loop, the starts past the first on an open chain
    let seam_links = if closed { &links[..] } else { links.get(1..)? };
    let mut seams = Vec::new();
    let mut seam_edges = Vec::new();
    for l in seam_links {
        let here = input.at_vertex.get(l.from as usize)?;
        let [seam] = here
            .iter()
            .copied()
            .filter(|e| !edges.contains(e))
            .collect::<Vec<_>>()[..]
        else {
            return None;
        };
        if here.len() != 3 || !is_line(rec, seam) {
            return None;
        }
        seams.push(input.point(far_vertex(rec, seam, l.from)?)?);
        seam_edges.push(seam);
    }
    let opens = if closed {
        None
    } else {
        let (first, last) = (links.first()?, links.last()?);
        Some([
            open_end(input, first.edge, first.from, cap, first.side)?,
            open_end(input, last.edge, last.to, cap, last.side)?,
        ])
    };
    let chain_ends = match &opens {
        None => None,
        Some([o0, o1]) => {
            let end = |o: &Open, v: u32| -> Option<ChainEnd<'_>> {
                Some(ChainEnd {
                    plane: surface(o.face)?,
                    down_to: input.point(far_vertex(rec, o.on_side, v)?)?,
                })
            };
            Some([end(o0, links.first()?.from)?, end(o1, links.last()?.to)?])
        }
    };
    let ChainRound { sections, faces } = chain::chain_round(&Chain {
        cap: surface(cap)?,
        cap_outward: outward(cap)?,
        links: chain_links,
        closed,
        seams,
        ends: chain_ends,
        size: chain_size,
        tolerance: rec.tolerance,
    })
    .or_else(|| left(&"not a chain of this kind, or no room on its faces"))?;
    // the whole rims' strips on the cap, judged on its plane: each clear of every link's strip or
    // touching it at a point. The chain's sides are square to the cap, so its blends lie over
    // their strips as a rim's does, and a point of the one is no nearer a link than on the plane.
    let mut judged_faces = std::collections::BTreeSet::new();
    let mut judged_edges: std::collections::BTreeSet<u32> = std::collections::BTreeSet::new();
    let mut contacts = std::collections::BTreeSet::new();
    for &s in strips {
        let Some(strip) = beside(input, cap, s) else {
            continue;
        };
        let mut here: Vec<V3> = Vec::new();
        let apart = links.iter().all(|l| {
            let room = shape(input, l.edge as usize).and_then(|edge| {
                touch::beside_edge(strip.centre, strip.radius, &edge, back, rec.tolerance)
            });
            if let Some(touch::Room::Touch(at)) = room {
                // (two links that meet there both say so)
                let tol = solidcore::blend::exact_round::made_tolerance(rec.tolerance);
                if !here.iter().any(|p| near(*p, at, tol)) {
                    here.push(at);
                }
            }
            room.is_some()
        });
        // any other is left to the checks below, as before
        if apart {
            judged_faces.insert(s);
            judged_edges.extend(&strip.edges);
            contacts.insert(strip.contact);
            touches.extend(here.into_iter().map(|at| Touch { face: cap, at }));
        }
    }
    // nothing else of the body within the rounds' reach
    let others: Vec<usize> = (0..rec.edges.len())
        .filter(|e| !idx(*e).is_some_and(|e| judged_edges.contains(&e)))
        .collect();
    let shapes: Vec<EdgeShape<'_>> = others
        .iter()
        .map(|&e| shape(input, e))
        .collect::<Option<_>>()?;
    let reach: Vec<(usize, f64)> = edges
        .iter()
        .map(|&e| {
            let place = others.binary_search(&(e as usize)).ok()?;
            Some((place, back.max(deep)))
        })
        .collect::<Option<_>>()?;
    let face_shapes: Vec<FaceShape<'_>> = rec
        .faces
        .iter()
        .enumerate()
        .filter(|(i, _)| !idx(*i).is_some_and(|i| judged_faces.contains(&i)))
        .map(|(i, f)| {
            let mut vertices = Vec::new();
            for l in &f.loops {
                if let Loop::Edges { edges: uses } = l {
                    for u in uses {
                        vertices.extend(rec.edges.get(u.edge as usize)?.vertices);
                    }
                }
            }
            Some(FaceShape {
                surface: input.surfaces.get(i)?.as_ref()?,
                net: input.nets.get(i).and_then(Option::as_ref),
                domain: f.domain,
                vertices,
            })
        })
        .collect::<Option<_>>()?;
    if !chain::clear_of_the_rest(&shapes, &face_shapes, &reach, rec.tolerance) {
        return left(&"the chain is not clear of the rest");
    }
    // the record: each section's contacts and arc, then each link's contacts and face
    let mut out = rec.clone();
    // the edges and vertices the rounds make or cut back, at the tolerance the fillet sessions
    // and `exact_round`'s line rounds give theirs, so what is built after the rounds (a
    // shell's imprint) meets them as it met those
    let tol = solidcore::blend::exact_round::made_tolerance(rec.tolerance);
    let mut touched: Vec<(u32, u32)> = Vec::new();
    let mut made: Vec<u32> = Vec::new();
    let mut made_as: Vec<Made> = Vec::new();
    let mut section_at: Vec<(u32, u32, u32)> = Vec::new();
    for (s, section) in sections.iter().enumerate() {
        let vtx = if s < links.len() {
            links.get(s)?.from
        } else {
            links.last()?.to
        };
        let ia = idx(out.vertices.len())?;
        out.vertices.push(Vertex {
            point: section.a,
            tolerance: tol,
        });
        let ib = idx(out.vertices.len())?;
        out.vertices.push(Vertex {
            point: section.b,
            tolerance: tol,
        });
        let ie = idx(out.edges.len())?;
        out.edges.push(Edge {
            curve: rc(section.curve.clone())?,
            nurbs: match &section.form {
                Some(form) => Some(rc(form.clone())?),
                None => None,
            },
            interval: [0.0, 1.0],
            vertices: [ia, ib],
            tolerance: tol,
            uses: Vec::new(),
        });
        let open = match &opens {
            Some([o0, _]) if s == 0 => Some(o0),
            Some([_, o1]) if s == sections.len() - 1 => Some(o1),
            _ => None,
        };
        if let Some(o) = open {
            // the cap's and the side's edges on the end plane end at the contacts; the plane's
            // loop takes the section between them
            let side = if s == 0 {
                links.first()?.side
            } else {
                links.last()?.side
            };
            move_line_end(&mut out, o.on_cap, vtx, ia)?;
            move_line_end(&mut out, o.on_side, vtx, ib)?;
            for pair in [
                (cap, o.on_cap),
                (o.face, o.on_cap),
                (side, o.on_side),
                (o.face, o.on_side),
                (o.face, ie),
            ] {
                touched.push(pair);
            }
            insert_between(&mut out, o.face, o.on_cap, o.on_side, ie)?;
        } else {
            let seam = *seam_edges.get(if closed { s } else { s.checked_sub(1)? })?;
            move_line_end(&mut out, seam, vtx, ib)?;
            let fs = input.faces_of(seam)?;
            touched.push((fs[0], seam));
            touched.push((fs[1], seam));
        }
        section_at.push((ia, ib, ie));
    }
    for (i, (l, face)) in links.iter().zip(&faces).enumerate() {
        let (a0, b0, e0) = *section_at.get(i)?;
        // the next section: the first again past a loop's last link
        let next = if closed && i + 1 == links.len() {
            0
        } else {
            i + 1
        };
        let (a1, b1, e1) = *section_at.get(next)?;
        let contact = |out: &mut r::Brep, (curve, form): &(k::Curve, Option<k::Curve>), vs| {
            let ie = idx(out.edges.len())?;
            out.edges.push(Edge {
                curve: rc(curve.clone())?,
                nurbs: match form {
                    Some(f) => Some(rc(f.clone())?),
                    None => None,
                },
                interval: [0.0, 1.0],
                vertices: vs,
                tolerance: tol,
                uses: Vec::new(),
            });
            Some(ie)
        };
        let ca = contact(&mut out, &face.cap_contact, [a0, a1])?;
        let cb = contact(&mut out, &face.side_contact, [b0, b1])?;
        // the cap's and the side's uses of the edge become the contact curves
        for (f, new) in [(cap, ca), (l.side, cb)] {
            let (li, pi, fwd) = use_in(rec, f, l.edge)?;
            if let Some(Loop::Edges { edges: uses }) =
                out.faces.get_mut(f as usize)?.loops.get_mut(li)
            {
                let u = uses.get_mut(pi)?;
                u.edge = new;
                u.forward = fwd != l.reversed;
                u.pcurve = bare_pcurve();
            }
            touched.push((f, new));
        }
        let fi = idx(out.faces.len())?;
        // the round's pcurves, exact: its sections along u at the link's ends, its contacts
        // along v, each the way its edge runs
        let ([u0, u1], [v0, v1]) = (face.u_span, face.v_span);
        let use_of = |edge: u32, forward: bool, from: [f64; 2], to: [f64; 2]| OrientedEdge {
            edge,
            forward,
            pcurve: Curve2::Spline {
                knots: vec![0.0, 0.0, 1.0, 1.0],
                points: vec![from, to],
            },
        };
        out.faces.push(Face {
            surface: record_surface(face.label.clone()).ok()?,
            nurbs: match &face.net {
                Some(net) => Some(record_surface(net.clone()).ok()?),
                None => None,
            },
            domain: face.domain,
            loops: vec![Loop::Edges {
                edges: vec![
                    use_of(e0, true, [u0, v0], [u1, v0]),
                    use_of(cb, true, [u1, v0], [u1, v1]),
                    use_of(e1, false, [u0, v1], [u1, v1]),
                    use_of(ca, false, [u0, v0], [u0, v1]),
                ],
            }],
        });
        let shell = out.shells.iter_mut().find_map(|s| match s {
            Shell::Faces { faces, .. } if faces.iter().any(|o| o.face == cap) => Some(faces),
            _ => None,
        })?;
        shell.push(OrientedFace {
            face: fi,
            forward: face.forward,
        });
        made.push(fi);
        made_as.push(match size {
            RimSize::Round(radius) => Made::Round {
                supports: [cap, l.side],
                radius,
                centre: face.centre,
                arc: face.arc,
            },
            _ => Made::Blend {
                supports: if on_cap { [cap, l.side] } else { [l.side, cap] },
                size,
                wedge: chain::WEDGE,
                centre: face.centre,
                arc: face.arc,
                uv: [None; 2],
            },
        });
    }
    // the plane faces the rounds change (the cap, a plane side, a plane a seam ends on): their
    // pcurves anew on the plane, exact, as `exact_round`'s, and their domains round their loops
    let changed: Vec<bool> = (0..out.edges.len())
        .map(|e| e >= rec.edges.len() || touched.iter().any(|&(_, t)| t as usize == e))
        .collect();
    let mut planes: Vec<u32> = touched.iter().map(|&(f, _)| f).collect();
    planes.sort_unstable();
    planes.dedup();
    planes.retain(|&f| input.plane(f).is_some());
    for &f in &planes {
        let (plane, _) = input.plane(f)?;
        let mut face = out.faces.get(f as usize)?.clone();
        // (a judged contact is beside every strip of the chain and unchanged: out of the check of
        // the face's loops, which takes no touch)
        let mut judged = Vec::new();
        for (i, l) in face.loops.iter_mut().enumerate() {
            let own = |l: &Loop| match l {
                Loop::Edges { edges } => edges.iter().all(|u| contacts.contains(&u.edge)),
                Loop::Vertex { .. } => false,
            };
            if f == cap && own(l) {
                let left = Loop::Edges { edges: Vec::new() };
                judged.push((i, std::mem::replace(l, left)));
            }
        }
        super::replane(
            &mut face,
            plane,
            &out.edges,
            &out.vertices,
            &changed,
            rec.tolerance,
        )?;
        for (i, l) in judged {
            *face.loops.get_mut(i)? = l;
        }
        *out.faces.get_mut(f as usize)? = face;
    }
    touched.retain(|(f, _)| !planes.contains(f));
    finish(rec, out, &touched, &made, made_as)
}

/// `out` (built on `rec`) in canonical order, each use the edit made or moved (`touched`, as
/// face and edge) left bare, and what each entity stands for in `rec`.
pub(super) fn finish(
    rec: &r::Brep,
    mut out: r::Brep,
    touched: &[(u32, u32)],
    made: &[u32],
    made_as: Vec<Made>,
) -> Option<Rounded> {
    for e in &mut out.edges {
        e.uses.clear();
    }
    let part = out.canonical().ok()?;
    let new_face = |old: u32| part.faces.iter().position(|&o| o == old).and_then(idx);
    let new_edge = |old: u32| part.edges.iter().position(|&o| o == old).and_then(idx);
    let mut bare = Vec::new();
    for &(face, edge) in touched {
        let (nf, ne) = (new_face(face)?, new_edge(edge)?);
        for (li, l) in part.brep.faces.get(nf as usize)?.loops.iter().enumerate() {
            if let Loop::Edges { edges: uses } = l {
                for (p, u) in uses.iter().enumerate() {
                    if u.edge == ne {
                        bare.push((nf, idx(li)?, idx(p)?));
                    }
                }
            }
        }
    }
    bare.sort_unstable();
    bare.dedup();
    let source = |list: &[u32], n: usize| -> Vec<Option<u32>> {
        list.iter()
            .map(|&o| ((o as usize) < n).then_some(o))
            .collect()
    };
    Some(Rounded {
        faces: source(&part.faces, rec.faces.len()),
        edges: source(&part.edges, rec.edges.len()),
        vertices: source(&part.vertices, rec.vertices.len()),
        made: made.iter().map(|&f| new_face(f)).collect::<Option<_>>()?,
        made_as,
        record: part.brep,
        bare,
    })
}

/// The chain's rounds on the kernel's body `b`, `picked` its edges, at `radius`:
/// [`round_chain`] on `b`'s record, put back into the kernel as `exact_round`'s rounds are.
/// `b` is a copy the caller owns: making its record gives its faces their trims. `None` where
/// they are not of the class.
///
/// # Errors
/// A cancellation, and the kernel's failures reading `b` or putting attributes on the result.
pub(crate) fn chain_on(
    k: &mut Kernel,
    b: &mut Brep,
    picked: &[EdgeId],
    radius: f64,
) -> solidcore::Result<Option<(Brep, Vec<FaceId>)>> {
    let (rec, order) = match solidcore_convert::brep::to_record(k, b) {
        Ok(x) => x,
        Err(solidcore_convert::brep::Unsupported::Kernel(e)) if e.is_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };
    let at: Option<Vec<u32>> = picked
        .iter()
        .map(|e| order.edges.iter().position(|x| x == e).and_then(idx))
        .collect();
    let Some(at) = at else {
        return Ok(None);
    };
    let Some(input) = read(&rec) else {
        return Ok(None);
    };
    let size = RimSize::Round(radius);
    let Some(rounded) = round_chain(&input, &at, size, &[], &[], &mut Vec::new()) else {
        return Ok(None);
    };
    on_kernel(k, b, &order, &rounded)
}

/// Whether `edges` (by `order`, else the body's own) can be a chain [`round_chain`] builds,
/// read on the kernel B-rep before anything is copied: each edge between two faces, one of them
/// a plane every edge lies on, and at least one not a line (lines alone are `exact_round`'s).
/// Only a sieve: the build decides.
fn may_be_chain(body: &crate::Body, order: Option<&crate::Order>, edges: &[usize]) -> bool {
    use solidcore::curve::curve::CurveKind;
    use solidcore::surface::surface::SurfaceKind;
    use solidcore::topology::{edge, face};
    crate::session::read_locked(body, |b| {
        let b: &Brep = b;
        let own;
        let ids: &[EdgeId] = if let Some(o) = order {
            &o.edges
        } else {
            own = b.edge_list().to_vec();
            &own
        };
        let mut common: Option<Vec<FaceId>> = None;
        let mut arcs = false;
        for &i in edges {
            let Some(&e) = ids.get(i) else {
                return false;
            };
            // (an edge that closes on itself is a rim, no link of a chain: [`round_chain`])
            if edge::is_closed(b, e).unwrap_or(false) {
                return false;
            }
            // a line, or (as the kernel holds an arc) another curve: the build reads which
            match edge::curve(b, e)
                .ok()
                .flatten()
                .map(solidcore::curve::curve::Curve::kind)
            {
                Some(CurveKind::Line(_)) => {}
                Some(_) => arcs = true,
                None => return false,
            }
            let Ok(fs) = solidcore::query::edge::edge_faces(b, e) else {
                return false;
            };
            if fs.len() != 2 {
                return false;
            }
            common = Some(match common {
                None => fs,
                Some(c) => c.into_iter().filter(|f| fs.contains(f)).collect(),
            });
        }
        arcs && common.is_some_and(|c| {
            c.iter().any(|&f| {
                face::p2::surface(b, f)
                    .ok()
                    .flatten()
                    .is_some_and(|s| matches!(s.kind(), SurfaceKind::Plane(_)))
            })
        })
    })
}

/// The round of `edges` (indices into `order`'s edges, or the body's own) at `radius` on
/// `body` where they make a chain of this module's class: the body takes the result, held to
/// its input's validity as every blend's is ([`super::super::blend_expect`],
/// [`super::super::done`], the caller's `judge` included), and the round's faces are returned
/// by index in the result's face list. `Ok(None)` where they are not of the class or the result
/// is not taken: the blend goes its usual way, the body untouched.
///
/// # Errors
/// [`crate::Error::ChangedMeanwhile`] where the body changed while the round was built; a stop
/// ([`crate::Error::Cancelled`], [`crate::Error::OutOfFuel`]). Any other error met here is
/// `Ok(None)`: the general way decides.
pub(crate) fn try_chain(
    body: &crate::Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    radius: f64,
    contract: crate::body::Contract,
    judge: Option<crate::body::FinishJudge>,
) -> crate::Result<Option<Vec<usize>>> {
    match built_chain(body, order, edges, radius, contract, judge) {
        Err(
            e @ (crate::Error::Cancelled
            | crate::Error::OutOfFuel { .. }
            | crate::Error::ChangedMeanwhile),
        ) => Err(e),
        Err(_) => Ok(None),
        built => built,
    }
}

/// [`try_chain`], its errors as they come.
fn built_chain(
    body: &crate::Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    radius: f64,
    contract: crate::body::Contract,
    judge: Option<crate::body::FinishJudge>,
) -> crate::Result<Option<Vec<usize>>> {
    use crate::session::with_body;
    // read on the body as it is: anything not of the class costs nothing more
    if !may_be_chain(body, order, edges) {
        return Ok(None);
    }
    // one copy, and how often the body had been opened to change when it was taken: the
    // rounds are built on it (making its record gives its faces their trims, which the body's
    // next check would meet as new), the picks mapped onto its own edges
    let (copy, copied_order, seen) = if let Some(o) = order {
        let (copy, mapped, seen) = body.copy_counted_with_order(o)?;
        (copy, Some(mapped), seen)
    } else {
        let (copy, seen) = body.copy_counted()?;
        (copy, None, seen)
    };
    let built = with_body("blend_exact_chain", &copy, |k, b| {
        let ids = copied_order
            .as_ref()
            .map_or_else(|| b.edge_list().to_vec(), |o| o.edges.clone());
        let picked: Option<Vec<EdgeId>> = edges.iter().map(|&i| ids.get(i).copied()).collect();
        let Some(picked) = picked else {
            return Ok(Ok::<_, crate::Error>(None));
        };
        Ok(Ok(chain_on(k, b, &picked, radius)?))
    })?;
    let Some((made, faces)) = built? else {
        return Ok(None);
    };
    let out = crate::Body::new(made);
    // the input held to its validity as every blend holds it, the result to that: checked on a
    // copy of the body as it came in
    let Ok(expect) = with_body("blend_exact_chain", &body.copy()?, |k, b| {
        Ok(Ok::<_, crate::Error>(
            super::super::blend_expect(k, b, contract)?.judged_by(judge),
        ))
    })?
    else {
        return Ok(None);
    };
    let taken = with_body("blend_exact_chain", &out, |k, b| {
        if super::super::done(k, b, expect, contract)?.is_err() {
            return Ok(Ok::<_, crate::Error>(None));
        }
        let list = b.face_list();
        Ok(Ok(Some(
            faces
                .iter()
                .filter_map(|f| list.iter().position(|x| x == f))
                .collect::<Vec<usize>>(),
        )))
    })?;
    let Ok(Some(native)) = taken else {
        return Ok(None);
    };
    if !body.take_from_unchanged(&out, seen) {
        return Err(crate::Error::ChangedMeanwhile);
    }
    Ok(Some(native))
}

#[cfg(test)]
#[allow(clippy::disallowed_methods)] // a test measures the round by hand
mod tests {
    use crate::blend::{blend_ordered, Blend, BlendOptions, Corners};
    use solidcore_record::brep as r;

    /// The record index of each edge of `rec` both of whose ends `keep` holds.
    fn edges_where(rec: &r::Brep, keep: impl Fn([f64; 3]) -> bool) -> Vec<usize> {
        rec.edges
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                e.vertices
                    .iter()
                    .all(|&v| keep(rec.vertices[v as usize].point))
            })
            .map(|(i, _)| i)
            .collect()
    }

    /// A 40 x 30 x 20 box with its four vertical edges rounded r 5, then its top rim (four lines
    /// and four quarter arcs, one closed tangent chain round the top face) rounded r 2: the
    /// rim's rounds are put together in closed form, a cylinder along each line and a torus
    /// along each arc, and the volume is the one
    /// Pappus's theorem gives: the prism less the spandrel, `(1 - pi/4) r^2`, along the straight
    /// runs and turned about each corner's axis at its centroid's distance from it.
    /// The rounded box of the test below with a small void just under its top rim's front run,
    /// within the rim round's reach: the chain is not built here (a void is another shell, which
    /// these rounds do not read), and the blend goes the general way.
    #[test]
    fn a_void_within_the_rim_round_s_reach_is_left_to_the_general_way() {
        let body = crate::make_box([0.0; 3], [40.0, 30.0, 20.0]).unwrap();
        let (rec, order) = body.to_record().unwrap();
        let vertical: Vec<usize> = edges_where(&rec, |p| {
            [0.0, 40.0].contains(&p[0]) && [0.0, 30.0].contains(&p[1])
        })
        .into_iter()
        .filter(|&i| {
            let [a, b] = rec.edges[i]
                .vertices
                .map(|v| rec.vertices[v as usize].point);
            a[0] == b[0] && a[1] == b[1]
        })
        .collect();
        blend_ordered(
            &body,
            &order,
            Blend::Round,
            &vertical,
            &[5.0],
            &[],
            Corners::Filled,
            BlendOptions::default(),
        )
        .unwrap();
        // 1.75 from the front top run's line at its nearest, inside the r 2 round's reach
        let void = crate::make_sphere([20.0, 1.8, 18.2], 0.8).unwrap();
        let body = crate::boolean::boolean(body, void, crate::boolean::BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let (rec, order) = body.to_record().unwrap();
        let rim = edges_where(&rec, |p| (p[2] - 20.0).abs() < 1e-9);
        assert_eq!(rim.len(), 8);
        let tried = super::try_chain(
            &body,
            Some(&order),
            &rim,
            2.0,
            crate::body::Contract::Closed,
            None,
        )
        .unwrap();
        assert!(tried.is_none(), "the void is in the round's reach");
    }

    #[test]
    fn a_rounded_box_s_top_rim_is_rounded_in_closed_form() {
        let body = crate::make_box([0.0; 3], [40.0, 30.0, 20.0]).unwrap();
        let (rec, order) = body.to_record().unwrap();
        let vertical = edges_where(&rec, |p| {
            [0.0, 40.0].contains(&p[0]) && [0.0, 30.0].contains(&p[1])
        });
        let vertical: Vec<usize> = vertical
            .into_iter()
            .filter(|&i| {
                let [a, b] = rec.edges[i]
                    .vertices
                    .map(|v| rec.vertices[v as usize].point);
                a[0] == b[0] && a[1] == b[1]
            })
            .collect();
        assert_eq!(vertical.len(), 4);
        blend_ordered(
            &body,
            &order,
            Blend::Round,
            &vertical,
            &[5.0],
            &[],
            Corners::Filled,
            BlendOptions::default(),
        )
        .unwrap();
        let (rec, order) = body.to_record().unwrap();
        let rim = edges_where(&rec, |p| (p[2] - 20.0).abs() < 1e-9);
        assert_eq!(rim.len(), 8);
        let made = blend_ordered(
            &body,
            &order,
            Blend::Round,
            &rim,
            &[2.0],
            &[],
            Corners::Filled,
            BlendOptions::default(),
        )
        .unwrap();
        assert_eq!(made.made.len(), 8);
        let (out, _) = body.to_record().unwrap();
        // the four corners' rounds and the rim's four straight runs (the fillet sessions trace
        // the runs' rounds as cones that only meet the planes within tolerance), and the tori
        let cylinders = out
            .faces
            .iter()
            .filter(|f| matches!(f.surface, r::Surface::Cylinder { .. }))
            .count();
        assert_eq!(cylinders, 8, "each straight run's round is a cylinder");
        // each corner's round is a torus, held as the sessions hold the circle class's rounds
        // (the surface of revolution of its section, with its definition), its NURBS form a
        // rational biquadratic net: about the vertical axis through its corner's centre, major
        // radius rc - r, tube centre r under the top, minor radius r; every point of it is on it
        let (rc, r) = (5.0f64, 2.0f64);
        let centres = [
            [rc, rc],
            [40.0 - rc, rc],
            [rc, 30.0 - rc],
            [40.0 - rc, 30.0 - rc],
        ];
        let mut tori = 0;
        for f in &out.faces {
            assert!(
                !matches!(f.surface, r::Surface::RationalSpline { .. }),
                "no round is left a bare NURBS"
            );
            let (
                r::Surface::Torus { .. } | r::Surface::Blend { .. },
                Some(r::Surface::RationalSpline { homogeneous, .. }),
            ) = (&f.surface, &f.nurbs)
            else {
                continue;
            };
            assert_eq!(
                (homogeneous.len(), homogeneous.iter().map(Vec::len).max()),
                (3, Some(3))
            );
            let bern = |t: f64| [(1.0 - t) * (1.0 - t), 2.0 * t * (1.0 - t), t * t];
            let at = |u: f64, v: f64| {
                let (bu, bv) = (bern(u), bern(v));
                let mut h = [0.0; 4];
                for (i, col) in homogeneous.iter().enumerate() {
                    for (j, c) in col.iter().enumerate() {
                        for (hk, ck) in h.iter_mut().zip(c) {
                            *hk += bu[i] * bv[j] * ck;
                        }
                    }
                }
                [h[0] / h[3], h[1] / h[3], h[2] / h[3]]
            };
            let mid = at(0.5, 0.5);
            let centre = centres
                .iter()
                .min_by(|a, b| {
                    let d = |c: &[f64; 2]| (mid[0] - c[0]).hypot(mid[1] - c[1]);
                    d(a).total_cmp(&d(b))
                })
                .unwrap();
            for i in 0..=8 {
                for j in 0..=8 {
                    let p = at(f64::from(i) / 8.0, f64::from(j) / 8.0);
                    let rho = (p[0] - centre[0]).hypot(p[1] - centre[1]);
                    let tube = (rho - (rc - r)).hypot(p[2] - (20.0 - r));
                    assert!(
                        (tube - r).abs() < 1e-9,
                        "{p:?} is {tube} from the core circle"
                    );
                }
            }
            tori += 1;
        }
        assert_eq!(tori, 4, "each corner's round is a torus");
        let v = body.volume(1e-10).unwrap();
        let pi = std::f64::consts::PI;
        let prism = (40.0 * 30.0 - (4.0 - pi) * rc * rc) * 20.0;
        let spandrel = (1.0 - pi / 4.0) * r * r;
        // the spandrel's centroid's distance from the corner, per r
        let k = (10.0 - 3.0 * pi) / (3.0 * (4.0 - pi));
        let straight = 2.0 * (40.0 - 2.0 * rc) + 2.0 * (30.0 - 2.0 * rc);
        let corners = 4.0 * (pi / 2.0) * spandrel * (rc - k * r);
        let want = prism - spandrel * straight - corners;
        assert!((v - want).abs() < 1e-7 * want, "{v} vs {want}");
    }
}
