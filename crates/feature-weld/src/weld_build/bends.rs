//! Fillets picked beside a bend that lies along another part (W374, B32-3, B32-4, B32-6, B34-6, B30-12): the heel
//! of a tray, a channel, an angle or a Z. The bead lies in the bend's curve, but a click lands as easily on the
//! wall above the bend or on one of the bend's two straight edges, and none of those makes a corner with that
//! part itself.

use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::{Body, FaceSurface, face_surface};

use super::{
    Picked, TOUCH, box_beyond, corner_as_faces, cross, distance_within, dot, face_as_faces, face_at, faces_meet, kept, on_face, one_face, to_segment,
    vadd, vscale, vsub, vunit,
};

/// Two faces with normals closer than this (a cosine) lie flat against each other, with no corner
/// between them: the limit `joint_face_read` goes by.
const FLAT: f64 = 0.9;

/// What [`lying`] is asked: the part and its bend, the click, and the faces the bend may lie on.
pub(super) type LyingAsked = (usize, usize, [u64; 3], Vec<(usize, usize)>);

/// A bend whose outside lies along a face of another part.
#[derive(Clone)]
pub(super) struct Lying {
    bend: usize,
    /// The bend's edge that lies there, and how far the click was from it.
    foot: usize,
    off: f64,
    /// A point on the bend halfway round it, over that face.
    at: [f64; 3],
    /// That face (its part, its index), its normal at the foot, and whether the bend starts out flat on it.
    on: (usize, usize),
    normal: [f64; 3],
    tangent: bool,
}

fn point(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

/// The two ends of an edge drawn through `points` that runs straight along `axis`.
fn along(points: &[Vec3], axis: [f64; 3]) -> Option<[[f64; 3]; 2]> {
    let ends = [point(*points.first()?), point(*points.last()?)];
    let way = vunit(vsub(ends[1], ends[0]))?;
    (dot(way, axis).abs() > 1.0 - 1e-6).then_some(ends)
}

/// Whether `face` of `body` is a cylinder; its axis.
fn axis_of(body: &Body, face: usize) -> Option<[f64; 3]> {
    match face_surface(body, face)? {
        FaceSurface::Cylinder { axis, .. } => Some([axis.vec().x, axis.vec().y, axis.vec().z]),
        _ => None,
    }
}

/// How the outside of face `bend` of part `part` lies along another part, nearest the click `near`: by one of its
/// straight edges on a face that runs on under the bend (one of `on`, any where that is empty). Read at places
/// along the edge, not at its ends: a tray may be longer than the plate it lies on. `None` for an inner bend or a
/// round face that does not lie so. (Several steps of one build ask it of the same click, each up to twelve places along the
/// bend against every part near: kept for the build.)
fn lying(part: usize, bend: usize, near: [f64; 3], parts: &[(&str, &Body)], on: &[(usize, usize)]) -> Option<Lying> {
    let key: LyingAsked = (part, bend, near.map(f64::to_bits), on.to_vec());
    let again = key.clone();
    kept(
        parts,
        |a| a.lying.get(&key).cloned(),
        |a, found| {
            a.lying.insert(again, found);
        },
        || lying_read(part, bend, near, parts, on),
    )
}

/// [`lying`] read from the parts.
fn lying_read(part: usize, bend: usize, near: [f64; 3], parts: &[(&str, &Body)], on: &[(usize, usize)]) -> Option<Lying> {
    let body = parts[part].1;
    let Some(FaceSurface::Cylinder { origin, axis, radius }) = face_surface(body, bend) else { return None };
    let (o, ax) = ([origin.x, origin.y, origin.z], [axis.vec().x, axis.vec().y, axis.vec().z]);
    let centre = |q: [f64; 3]| vadd(o, vscale(ax, dot(vsub(q, o), ax)));
    let edges = body.edge_faces_and_points();
    let straight: Vec<(usize, [[f64; 3]; 2])> = edges
        .iter()
        .enumerate()
        .filter(|(_, (fs, _))| fs.len() == 2 && fs[0] != fs[1] && fs.contains(&(bend as u32)))
        .filter_map(|(i, (_, points))| Some((i, along(points, ax)?)))
        .collect();
    let mut best: Option<Lying> = None;
    for &(foot, [a, b]) in &straight {
        let off = to_segment(near, [a, b]);
        if best.as_ref().is_some_and(|l| l.off <= off) {
            continue;
        }
        // halfway round, between this edge and the bend's other one
        let Some(u) = vunit(vsub(a, centre(a))) else { continue };
        let turned = |w: &[f64; 3]| dot(vsub(*w, u), vsub(*w, u)) > 1e-12;
        let Some(w) = straight.iter().filter_map(|(_, [c, _])| vunit(vsub(*c, centre(*c)))).find(turned) else { continue };
        // (half a turn, a hem: square to the two)
        let Some(way) = vunit(vadd(u, w)).or_else(|| vunit(cross(ax, u))) else { continue };
        let run = vsub(b, a);
        let clicked = (dot(vsub(near, a), run) / dot(run, run)).clamp(0.02, 0.98);
        let found = [clicked, 0.5, 0.1, 0.3, 0.7, 0.9].into_iter().find_map(|t| {
            let e = vadd(a, vscale(run, t));
            let (at, n) = [way, vscale(way, -1.0)].into_iter().find_map(|way| {
                let (at, n) = on_face(body, bend, vadd(centre(e), vscale(way, radius)), TOUCH)?;
                // (an inner bend looks at its axis)
                (dot(n, way) > 0.0).then_some((at, n))
            })?;
            let mut others = parts.iter().enumerate().filter(|&(i, (_, other))| i != part && !box_beyond(other, e, TOUCH));
            others.find_map(|(i, (_, other))| {
                let faces = other.faces_within(e.into(), TOUCH).ok()?;
                faces.into_iter().map(|(g, _)| g).filter(|&g| on.is_empty() || on.contains(&(i, g))).find_map(|g| {
                    let (v, m) = on_face(other, g, at, 2.0 * radius + TOUCH)?;
                    // that face lies straight under the bend, and the two make a corner there
                    let up = vsub(at, v);
                    let aside = vsub(up, vscale(m, dot(up, m)));
                    if dot(up, m) <= TOUCH || dot(aside, aside).sqrt() > TOUCH || dot(n, m).abs() > FLAT {
                        return None;
                    }
                    let (_, normal) = on_face(other, g, e, TOUCH)?;
                    let tangent = on_face(body, bend, e, TOUCH).is_some_and(|(_, n)| dot(n, normal) < -FLAT);
                    Some(Lying { bend, foot, off, at, on: (i, g), normal, tangent })
                })
            })
        });
        best = found.or(best);
    }
    best
}

/// The bend an edge picked as `p` means: `p` runs between a flat face and a bend lying along another part, as the
/// foot the bend lies on there or as its other edge, up at the wall. `None` where the edge has a joint of its own.
fn beside_edge(p: &Picked, parts: &[(&str, &Body)]) -> Option<Lying> {
    let q = p.at?;
    let body = parts[p.part].1;
    let edges = body.edge_faces_and_points();
    let (faces, points) = edges.get(p.index)?;
    let [f, g] = faces[..] else { return None };
    let (bend, flat) = [(f as usize, g as usize), (g as usize, f as usize)]
        .into_iter()
        .find(|&(bend, flat)| axis_of(body, bend).is_some() && body.face_plane_normal(flat).ok().flatten().is_some())?;
    along(points, axis_of(body, bend)?)?;
    let found = lying(p.part, bend, q, parts, &[])?;
    if found.foot == p.index {
        // (a flat face rising from the foot the other way makes a corner of its own there)
        let lies_flat = body.face_plane_normal(flat).ok().flatten().is_some_and(|n| dot(n.value, found.normal) < -FLAT);
        if !found.tangent || !lies_flat {
            return None;
        }
    } else if parts.iter().enumerate().any(|(i, (_, other))| i != p.part && distance_within(other, q, TOUCH) <= TOUCH) {
        return None;
    }
    corner_as_faces(q, parts).is_none().then_some(found)
}

/// The bends a flat face picked as `p` (one of `line`) runs into that lie along another part: along the faces
/// picked on other parts where there are any, else along the face nearest the click. None where the flat face
/// makes a corner itself, with another part or with a wall of its own part picked too.
fn below_wall(p: &Picked, line: &[Picked], parts: &[(&str, &Body)]) -> Vec<Lying> {
    let Some(at) = p.at else { return Vec::new() };
    let body = parts[p.part].1;
    let normal = |i: usize| body.face_plane_normal(i).ok().flatten().map(|n| n.value);
    let Some(n) = normal(p.index) else { return Vec::new() };
    let across: Vec<&Picked> = line.iter().filter(|o| !o.edge && o.part != p.part).collect();
    let on: Vec<(usize, usize)> = across.iter().map(|o| (o.part, o.index)).collect();
    let mut bends: Vec<Lying> = Vec::new();
    for (i, (faces, points)) in body.edge_faces_and_points().iter().enumerate() {
        if !faces.contains(&(p.index as u32)) {
            continue;
        }
        for bend in faces.iter().map(|&f| f as usize).filter(|&f| f != p.index) {
            if bends.iter().any(|l| l.bend == bend) || axis_of(body, bend).and_then(|axis| along(points, axis)).is_none() {
                continue;
            }
            bends.extend(lying(p.part, bend, at, parts, &on).filter(|l| l.foot != i));
        }
    }
    if bends.is_empty() {
        return bends;
    }
    // two walls of one folded part that look at each other: the fillet inside their corner
    let faces_it = |o: &Picked| {
        let Some((q, m)) = o.at.zip(normal(o.index)) else { return false };
        dot(n, vsub(q, at)) > TOUCH && dot(m, vsub(at, q)) > TOUCH
    };
    if line.iter().any(|o| !o.edge && o.part == p.part && o.index != p.index && faces_it(o)) {
        return Vec::new();
    }
    let meets = |o: &Picked| o.at.is_some_and(|q| faces_meet((p, at), (o, q), parts).is_some());
    if !across.is_empty() {
        return if across.into_iter().any(meets) { Vec::new() } else { bends };
    }
    // (read as [`super::picked`] reads the click, so the bead lies where the symbol points: a shelf on the wall, far
    // from the click, before the bend: W473)
    let beside = match one_face::near_the_joint(vec![*p], parts)[..] {
        [_, other] => Some(other),
        _ => {
            face_as_faces(p, at, parts).and_then(|[_, q]| face_at(parts, q).map(|(part, index, _)| Picked { part, index, at: Some(q), edge: false }))
        }
    };
    if beside.is_some_and(|o| meets(&o)) {
        return Vec::new();
    }
    // (every stretch of a bend cut through by a cutout, SM26; not the bend at a web's other end)
    let nearest = bends.iter().min_by(|x, y| x.off.total_cmp(&y.off)).map(|l| l.on);
    bends.retain(|l| Some(l.on) == nearest);
    bends
}

/// The picks of `line` with each that stands for a bend lying along another part ([`below_wall`],
/// [`beside_edge`]) swapped for a pick on that bend, each with the place in `line` it comes from. `None` where
/// no pick does.
pub(super) fn feet(line: &[Picked], parts: &[(&str, &Body)]) -> Option<Vec<(usize, Picked)>> {
    let mut out: Vec<(usize, Picked)> = Vec::with_capacity(line.len());
    let mut swapped = false;
    for (i, p) in line.iter().enumerate() {
        let bends = if p.edge { beside_edge(p, parts).into_iter().collect() } else { below_wall(p, line, parts) };
        if bends.is_empty() {
            out.push((i, *p));
            continue;
        }
        swapped = true;
        for l in bends {
            // (the bend picked as well, or by both its edges: once)
            let there = |q: &Picked| !q.edge && q.part == p.part && q.index == l.bend;
            if !line.iter().any(there) && !out.iter().any(|(_, q)| there(q)) {
                out.push((i, Picked { part: p.part, index: l.bend, at: Some(l.at), edge: false }));
            }
        }
    }
    swapped.then_some(out)
}

/// A bend (its part, its face) and the ends of its edge that lies on another part.
pub(super) type Heel = ((usize, usize), [[f64; 3]; 2]);

/// The heels under the walls clicked in `line` whose bend a cutout leaves in several (SM26): the ones meant, nearest
/// each click or picked themselves, and the others (W536: one click, one foot). None for a wall with one heel.
pub(super) fn heels_clicked(line: &[Picked], parts: &[(&str, &Body)]) -> [Vec<Heel>; 2] {
    let edges = |part: usize| parts[part].1.edge_faces_and_points();
    let (mut own, mut others): (Vec<Heel>, Vec<Heel>) = (Vec::new(), Vec::new());
    for p in line.iter().filter(|p| !p.edge) {
        let mut heels: Vec<(f64, Heel)> = below_wall(p, line, parts)
            .iter()
            .filter_map(|l| {
                let edges = edges(p.part);
                let (_, points) = edges.get(l.foot)?;
                Some((l.off, ((p.part, l.bend), [point(*points.first()?), point(*points.last()?)])))
            })
            .collect();
        heels.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut left: Vec<Heel> = heels.into_iter().map(|(_, heel)| heel).collect();
        if left.len() < 2 {
            continue;
        }
        // (one bend in several faces, end to end, is one heel)
        let mut foot = vec![left.remove(0)];
        let runs_on = |a: &Heel, b: &Heel| a.1.iter().any(|&u| b.1.iter().any(|&v| to_segment(u, [v, v]) <= TOUCH));
        while let Some(next) = left.iter().position(|heel| foot.iter().any(|of| runs_on(heel, of))) {
            foot.push(left.remove(next));
        }
        own.extend(foot);
        others.extend(left);
    }
    let picked = |&((part, bend), _): &Heel| {
        line.iter()
            .filter(|p| p.part == part)
            .any(|p| if p.edge { edges(part).get(p.index).is_some_and(|(faces, _)| faces.contains(&(bend as u32))) } else { p.index == bend })
    };
    let (meant, mut others): (Vec<Heel>, Vec<Heel>) = others.into_iter().partition(picked);
    own.extend(meant);
    others.retain(|heel| !own.contains(heel));
    [own, others].map(|heels| {
        let mut once: Vec<Heel> = Vec::new();
        for heel in heels {
            if !once.contains(&heel) {
                once.push(heel);
            }
        }
        once
    })
}

/// Whether `p` is a bend lying along another part, or an edge that stands for one: a fillet, not the butt weld a
/// round face looking at a part over a gap reads as (B37-U3). Not a box section's rounded corner: a flare
/// groove, a butt weld (W420).
pub(super) fn names_heel(p: &Picked, parts: &[(&str, &Body)]) -> bool {
    if p.edge {
        return beside_edge(p, parts).is_some();
    }
    p.at.and_then(|at| lying(p.part, p.index, at, parts, &[])).is_some_and(|l| l.tangent) && !of_a_section(parts[p.part].1, p.index)
}

/// The wall (mm) of the rectangular tube `body` with a rounded corner of radius `r`: between two flats square to each
/// other, a hollow behind them. `None` for a bar, drilled across or not, a pipe, a bent sheet and a solid block.
/// shortcut: where a corner is stored in several faces, or as [`of_a_section`], none is found; the radius modelled counts.
pub(super) fn tube_wall(body: &Body, r: f64) -> Option<f64> {
    let edges = body.edge_faces_and_points();
    (0..body.face_count()).find_map(|corner| {
        let rounded = matches!(face_surface(body, corner), Some(FaceSurface::Cylinder { radius, .. }) if (radius - r).abs() <= TOUCH);
        let axis = axis_of(body, corner).filter(|_| rounded && of_a_section(body, corner))?;
        let mut sides: Vec<(usize, [f64; 3])> = Vec::new();
        for f in edges.iter().filter(|(faces, _)| faces.contains(&(corner as u32))).flat_map(|(faces, _)| faces).map(|&f| f as usize) {
            let normal = body.face_plane_normal(f).ok().flatten().map(|n| n.value).filter(|n| dot(*n, axis).abs() < 1e-6);
            if let Some(n) = normal.filter(|_| !sides.iter().any(|(side, _)| *side == f)) {
                sides.push((f, n));
            }
        }
        let [(side, n), (_, m)] = sides[..] else { return None };
        let inside = vsub(crate::weld_plug::inner_point(body, side)?, vscale(n, TOUCH));
        // (through the wall, and on through the one across: a solid has its far side only)
        let hits = body.face_hits_by_ray(inside, vscale(n, -1.0)).ok().filter(|hits| hits.len() > 1 && dot(n, m).abs() < 1e-6)?;
        let wall = hits.iter().min_by(|a, b| a.distance.total_cmp(&b.distance))?;
        // (a wall is as thick all along: not a solid bar with a hole drilled across it, W616b)
        let level = body.face_plane_normal(wall.face).ok().flatten().is_some_and(|k| dot(k.value, n).abs() > 1.0 - 1e-6);
        level.then_some(wall.distance + TOUCH)
    })
}

/// Whether the skin round `bend` closes on itself, flats and rounds along one axis: a box section's or a rounded
/// bar's, where a folded sheet's ends at the sheet's edges.
/// shortcut: a section with a slot cut along it or a split wall reads as a folded sheet; walk round the cut if
/// a click on such a corner should propose the flare.
fn of_a_section(body: &Body, bend: usize) -> bool {
    let Some(axis) = axis_of(body, bend) else { return false };
    let edges = body.edge_faces_and_points();
    let mut skin = vec![bend];
    let mut next = 0;
    while let Some(&f) = skin.get(next) {
        next += 1;
        let along_it = match axis_of(body, f) {
            Some(other) => dot(other, axis).abs() > 1.0 - 1e-6,
            None => body.face_plane_normal(f).ok().flatten().is_some_and(|n| dot(n.value, axis).abs() < 1e-6),
        };
        if !along_it {
            return false;
        }
        for (faces, points) in edges.iter().filter(|(faces, _)| faces.contains(&(f as u32))) {
            let Some(last) = points.len().checked_sub(1) else { continue };
            let middle = vscale(vadd(point(points[last / 2]), point(points[points.len() / 2])), 0.5);
            let looks = |g: usize| body.face_normal_at(g, middle.into()).ok().flatten().map(point);
            for g in faces.iter().map(|&g| g as usize).filter(|&g| g != f) {
                let smooth = looks(f).zip(looks(g)).is_some_and(|(n, m)| dot(n, m) > 0.999);
                // (smooth along its length, and not round its ends: a block with every edge rounded is no section)
                if smooth != along(points, axis).is_some() {
                    return false;
                }
                if smooth && !skin.contains(&g) {
                    skin.push(g);
                }
            }
        }
    }
    true
}
