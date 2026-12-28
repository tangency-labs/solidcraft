//! The seam between two walls of one part, named by the walls' faces: two walls of a folded box,
//! picked on their inside or outside, stand beside each other along one edge of each, and the weld
//! lies there, not where the faces were clicked.

use solidcraft_kernel::Body;
use solidcraft_kernel::ops::join_pieces;

use super::beside::place_on;
use super::{DEFAULT_REACH_MM, Picked, TOUCH, dot, end_across, picked, to_segment, two_largest, vadd, vscale, vsub, vunit};
use crate::weld::WeldSettings;
use crate::weld_fillet_apart::FilletNotice;
use crate::weld_tolerance::{AWS_SHEET_CORNER_MAX, Deviation, Family, Joint, Sizes};

type P3 = [f64; 3];

/// Faces looking at each other within 20° are two ends of a slit, no walls round a corner (cos 20°).
pub(super) const FACING: f64 = 0.939_692_620_785_908_4;

/// The most a groove's bevel leans to the root face beside it (cos 60°), as a rolled sheet's end to its skin.
const LEAN: f64 = 0.5;

/// A straight edge: its index, a point on it, its unit direction and its stretch along that from
/// the part's origin.
struct Line {
    edge: usize,
    on: P3,
    along: P3,
    span: [f64; 2],
}

fn normal(body: &Body, face: usize) -> Option<P3> {
    body.face_plane_normal(face).ok().flatten().map(|n| n.value)
}

/// How far `p` lies from the line through `on` along the unit `along`.
fn off_line(p: P3, on: P3, along: P3) -> f64 {
    let v = vsub(p, on);
    let w = vsub(v, vscale(along, dot(v, along)));
    dot(w, w).sqrt()
}

/// Edge `edge` of a part (`edges`: its [`Body::edge_faces_and_points`]); `None` where it is not straight.
fn straight(edges: &[(Vec<u32>, Vec<solidcraft_kernel::api::Vec3>)], edge: usize) -> Option<Line> {
    let points = &edges.get(edge)?.1;
    let (p, q) = (points.first()?, points.last()?);
    let (on, end) = ([p.x, p.y, p.z], [q.x, q.y, q.z]);
    let along = vunit(vsub(end, on))?;
    let level = points.iter().all(|v| off_line([v.x, v.y, v.z], on, along) < 1e-5);
    level.then_some(Line { edge, on, along, span: [dot(on, along), dot(end, along)] })
}

/// Picks `a` and `b` of one part, at least one of them a flat side of a wall, moved onto the edges
/// the two walls stand beside each other with: the nearest two parallel edges of the picked faces
/// (a picked edge stays), where a side's edge has the wall's narrower flat end across it. `None`
/// where the picks already name the ends or edges, are two ends of a slit, or share the edge (one
/// solid corner). One face clicked twice, on either side of a slit it goes round the foot of: the slit's
/// two edges.
pub(super) fn seam_edges(body: &Body, a: &Picked, b: &Picked) -> Option<[Picked; 2]> {
    if a.part != b.part || (a.edge && b.edge) {
        return None;
    }
    let facing = if a.edge || b.edge { 0.0 } else { dot(normal(body, a.index)?, normal(body, b.index)?) };
    if facing < -FACING {
        return None;
    }
    let edges = body.edge_faces_and_points();
    let line = |edge: usize| straight(&edges, edge);
    let lines = |p: &Picked| -> Vec<Line> {
        if p.edge {
            return line(p.index).into_iter().collect();
        }
        (0..edges.len()).filter(|&e| edges[e].0.contains(&(p.index as u32))).filter_map(line).collect()
    };
    let (of_a, of_b) = (lines(a), lines(b));
    // (of one face, only a slit's two edges between the clicks: each nearer its own click, the ends there
    // looking at each other)
    let one_face = !a.edge && !b.edge && a.index == b.index;
    let ends = |l: &Line| [l.on, vadd(l.on, vscale(l.along, l.span[1] - l.span[0]))];
    let nearer = |p: &Picked, l: &Line, than: &Line| p.at.is_some_and(|q| to_segment(q, ends(l)) < to_segment(q, ends(than)));
    let looks_at = |l: &Line, to: &Line| {
        let end = edges[l.edge].0.iter().map(|&f| f as usize).find(|&f| f != a.index);
        end.and_then(|f| normal(body, f)).is_some_and(|n| dot(vsub(to.on, l.on), n) > 0.0)
    };
    let slit = |x: &Line, y: &Line| {
        let near = off_line(y.on, x.on, x.along) <= DEFAULT_REACH_MM;
        near && nearer(a, x, y) && nearer(b, y, x) && looks_at(x, y) && looks_at(y, x)
    };
    // every two that run beside each other: how far apart, how long, and the middle of that stretch
    let mut pairs: Vec<(f64, f64, &Line, &Line, f64)> = Vec::new();
    for x in &of_a {
        for y in &of_b {
            if dot(x.along, y.along).abs() < 1.0 - 1e-6 || (one_face && !slit(x, y)) {
                continue;
            }
            let ends = [y.on, vadd(y.on, vscale(y.along, y.span[1] - y.span[0]))].map(|p| dot(p, x.along));
            let (lo, hi) = (x.span[0].max(ends[0].min(ends[1])), x.span[1].min(ends[0].max(ends[1])));
            if hi - lo < 1e-6 {
                continue;
            }
            pairs.push((off_line(y.on, x.on, x.along), hi - lo, x, y, (lo + hi) / 2.0));
        }
    }
    // the nearest two up the seam, not a scrap of edge nearer by (the corner of the floor's rim
    // under both walls' outer faces)
    let longest = pairs.iter().map(|p| p.1).fold(0.0, f64::max);
    let (gap, _, x, y, middle) = pairs.into_iter().filter(|p| p.1 > longest / 2.0).min_by(|p, q| p.0.total_cmp(&q.0))?;
    // one edge of both faces is a solid corner; faces in one plane far apart are no seam
    if (x.edge == y.edge && edges[x.edge].0.len() <= 2) || (facing > FACING && gap > DEFAULT_REACH_MM) {
        return None;
    }
    // how wide a face stands across the seam
    let across = |face: usize, l: &Line| {
        let of_face = edges.iter().filter(|(fs, _)| fs.contains(&(face as u32))).flat_map(|(_, ps)| ps);
        of_face.map(|v| off_line([v.x, v.y, v.z], l.on, l.along)).fold(0.0, f64::max)
    };
    // whether the pick is a wall's side, its end across the edge
    let side = |p: &Picked, l: &Line| -> Option<bool> {
        if p.edge {
            return Some(false);
        }
        let beside = edges[l.edge].0.iter().map(|&f| f as usize).filter(|&f| f != p.index && normal(body, f).is_some());
        let end = beside.map(|f| across(f, l)).min_by(f64::total_cmp)?;
        Some(end < across(p.index, l) - TOUCH)
    };
    if !side(a, x)? && !side(b, y)? {
        return None;
    }
    let on = |l: &Line, at: f64| vadd(l.on, vscale(l.along, at - l.span[0]));
    let at_x = on(x, middle);
    let at_y = on(y, dot(at_x, y.along));
    Some([(x, at_x), (y, at_y)].map(|(l, at)| Picked { part: a.part, index: l.edge, at: Some(at), edge: true }))
}

/// The two edges ([`seam_edges`]) of the slit in one wall of `body` that clicks `a` and `b` lie on either side
/// of: on the wall's one face, or on a face of each piece, looking the same way; or one of them on the slit's
/// own edge there.
pub(super) fn slit_in_wall(body: &Body, a: &Picked, b: &Picked) -> Option<[Picked; 2]> {
    if a.part != b.part || (a.edge && b.edge) {
        return None;
    }
    let way = normal(body, if a.edge { b.index } else { a.index })?;
    let edges = body.edge_faces_and_points();
    let on_wall = |p: &Picked| -> Option<Picked> {
        let faces: Vec<usize> = if p.edge { edges.get(p.index)?.0.iter().map(|&f| f as usize).collect() } else { vec![p.index] };
        let index = faces.into_iter().find(|&f| normal(body, f).is_some_and(|n| dot(n, way) > FACING))?;
        Some(Picked { index, edge: false, ..*p })
    };
    let slit = seam_edges(body, &on_wall(a)?, &on_wall(b)?)?;
    let own = |(p, side): (&Picked, &Picked)| !p.edge || p.index == side.index;
    [a, b].into_iter().zip(&slit).all(own).then_some(slit)
}

/// The flat end across the slit from the one that the edge picked at `a` borders along it: looked for from
/// half way over that end, as a line square to an end a degree off parallel misses the other one at its very
/// edge. `None` for another edge, or a sheet's large side (a hem's leg under its panel is no seam).
pub(super) fn end_beside(body: &Body, a: &Picked) -> Option<Picked> {
    let edges = body.edge_faces_and_points();
    let (own, at) = (straight(&edges, a.index)?, a.at?);
    let large = two_largest(body);
    let mut ends = edges[a.index].0.iter().map(|&f| f as usize).filter(|f| !large.contains(f));
    ends.find_map(|end| {
        let of_end = (0..edges.len()).filter(|&e| e != a.index && edges[e].0.contains(&(end as u32)));
        let far = of_end.filter_map(|e| straight(&edges, e)).find(|l| dot(l.along, own.along).abs() > 1.0 - 1e-6)?;
        let over = vsub(vadd(far.on, vscale(far.along, dot(vsub(at, far.on), far.along))), at);
        let (index, at) = end_across(body, end, vadd(at, vscale(over, 0.5)))?;
        (!large.contains(&index)).then_some(Picked { part: a.part, index, at: Some(at), edge: false })
    })
}

/// Picks `a` and `b` on the two flat ends of one part facing each other across a slit (a folded box's
/// return flanges meeting in a mitre), moved onto the two edges beside each other on one side of the
/// sheet: the side of the one edge picked, else (two faces, or an edge of each side: a click through
/// the slit takes the lower one, B31-5) the one farther from the part's middle, as
/// [`slit_fill`](super::slit_fill) reads two faces. `None` where they name one side already, or no
/// slit between two ends alike.
pub(super) fn slit_edges(body: &Body, a: &Picked, b: &Picked) -> Option<[Picked; 2]> {
    if a.part != b.part {
        return None;
    }
    let ab = vsub(b.at?, a.at?);
    let edges = body.edge_faces_and_points();
    // the flat end each pick lies on: the face picked, or of an edge's faces the one looking to the other pick
    let end = |p: &Picked, towards: P3| -> Option<(usize, P3)> {
        if !p.edge {
            return normal(body, p.index).map(|n| (p.index, n));
        }
        let flat = edges.get(p.index)?.0.iter().filter_map(|&f| normal(body, f as usize).map(|n| (f as usize, n)));
        flat.max_by(|x, y| dot(x.1, towards).total_cmp(&dot(y.1, towards)))
    };
    let ((fa, na), (fb, nb)) = (end(a, ab)?, end(b, vscale(ab, -1.0))?);
    let gap = dot(ab, na);
    if dot(na, nb) > -FACING || gap <= 0.0 || gap > DEFAULT_REACH_MM {
        return None;
    }
    let of = |f: usize, e: &usize| edges[*e].0.contains(&(f as u32));
    let lines = |f: usize| -> Vec<Line> { (0..edges.len()).filter(|e| of(f, e)).filter_map(|e| straight(&edges, e)).collect() };
    let (of_a, of_b) = (lines(fa), lines(fb));
    let parallel = |x: P3, y: P3| dot(x, y).abs() > 1.0 - 1e-6;
    // along the slit: the longest way both ends run
    let long = |l: &Line| l.span[1] - l.span[0];
    let pairs = of_a.iter().flat_map(|x| of_b.iter().filter(move |y| parallel(x.along, y.along)).map(move |y| (long(x).min(long(y)), x.along)));
    let along = pairs.max_by(|p, q| p.0.total_cmp(&q.0))?.1;
    let run = |ls: Vec<Line>| -> Option<[Line; 2]> { ls.into_iter().filter(|l| parallel(l.along, along)).collect::<Vec<_>>().try_into().ok() };
    let (xs, mut ys) = (run(of_a)?, run(of_b)?);
    let between = |x: &Line, y: &Line| off_line(y.on, x.on, x.along);
    if between(&xs[0], &ys[0]) + between(&xs[1], &ys[1]) > between(&xs[0], &ys[1]) + between(&xs[1], &ys[0]) {
        ys.swap(0, 1);
    }
    // (a wall's side across from another wall's end is no end: its far edge is no side of the sheet)
    if (between(&xs[0], &xs[1]) - between(&ys[0], &ys[1])).abs() > TOUCH {
        return None;
    }
    // the side an edge picked names; an edge across the slit's run names none, and stays as picked
    let side = |p: &Picked, ls: &[Line; 2]| if p.edge { ls.iter().position(|l| l.edge == p.index).map(Some) } else { Some(None) };
    let k = match (side(a, &xs)?, side(b, &ys)?) {
        (Some(i), Some(j)) if i == j => return None,
        (Some(i), None) | (None, Some(i)) => i,
        _ => {
            let r = body.exact_bounds().ok()?;
            let middle: [f64; 3] = ((r.min + r.max) / 2.0).into();
            let far = |l: &Line| off_line(middle, l.on, l.along);
            usize::from(far(&xs[1]) > far(&xs[0]))
        }
    };
    let on = |l: &Line, p: &Picked| -> Option<Picked> {
        let t = dot(p.at?, l.along).max(l.span[0]).min(l.span[1]);
        Some(Picked { part: a.part, index: l.edge, at: Some(vadd(l.on, vscale(l.along, t - l.span[0]))), edge: true })
    };
    Some([on(&xs[k], a)?, on(&ys[k], b)?])
}

/// `s` with its two picks moved onto the seam between the walls they lie on ([`seam_edges`]).
/// `None` where it has not two, or they name the seam already.
pub(super) fn seam_picks(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<WeldSettings> {
    picks_moved(s, parts, seam_edges)
}

/// `s` with its two picks moved onto one side of the slit between the ends they lie on
/// ([`slit_edges`]), where a cap can stand there: beside flat faces, and not between a hem's leg
/// and its panel.
pub(super) fn slit_picks(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<WeldSettings> {
    picks_moved(s, parts, |body, a, b| {
        let toes = slit_edges(body, a, b)?;
        let edges = body.edge_faces_and_points();
        let flat = toes.iter().all(|t| edges[t.index].0.iter().all(|&f| normal(body, f as usize).is_some()));
        let large = two_largest(body);
        let hem = [a, b].iter().any(|p| !p.edge && large.contains(&p.index));
        (flat && !hem).then_some(toes)
    })
}

/// `s` with its two picks as `to` moves them on their part; `None` where it has not two, or `to` gives none.
fn picks_moved(s: &WeldSettings, parts: &[(&str, &Body)], to: impl Fn(&Body, &Picked, &Picked) -> Option<[Picked; 2]>) -> Option<WeldSettings> {
    let mut read = Vec::new();
    for (group, picks) in &s.picks {
        let places = picks.iter().enumerate().filter(|(_, p)| p.point.is_none()).map(|(i, _)| i);
        read.extend(places.zip(picked(s, group, parts).ok()?).map(|(i, p)| (group, i, p)));
    }
    let [(group_a, i, a), (group_b, j, b)] = read[..] else { return None };
    let [on_a, on_b] = to(parts[a.part].1, &a, &b)?;
    let mut moved = s.clone();
    for (group, i, to) in [(group_a, i, on_a), (group_b, j, on_b)] {
        let pick = moved.picks.get_mut(group)?.get_mut(i)?;
        pick.edge = to.at;
        pick.face = None;
        pick.index = Some(to.index);
        pick.name = None;
        pick.from_edges = None;
    }
    Some(moved)
}

/// Whether an edge weld's picks are one flat face of each of two parts, their planes more than 20° from
/// parallel: no two plates' flush ends.
pub(super) fn turned_faces(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    let Ok(line) = picked(s, "line", parts) else { return false };
    let [a, b] = line[..] else { return false };
    let normal = |p: Picked| if p.edge { None } else { normal(parts[p.part].1, p.index) };
    a.part != b.part && normal(a).zip(normal(b)).is_some_and(|(m, n)| dot(m, n).abs() < FACING)
}

/// The two solid parts the picks of `s` lie on, side by side as one part of two pieces, and the settings
/// with their picks on it, called by the first one's name. `None` where the picks name one part or more
/// than two, or a pick is not found on the one part.
pub(super) fn as_one_part<'p>(s: &WeldSettings, parts: &[(&'p str, &Body)]) -> Option<(&'p str, WeldSettings, Body)> {
    let mut named: Vec<usize> = Vec::new();
    for group in s.picks.keys() {
        for p in picked(s, group, parts).ok()? {
            if !named.contains(&p.part) {
                named.push(p.part);
            }
        }
    }
    let [a, b] = named[..] else { return None };
    if [a, b].iter().any(|&i| parts[i].1.is_mesh() || parts[i].1.is_surface()) {
        return None;
    }
    let one = join_pieces(vec![parts[a].1.clone(), parts[b].1.clone()]).ok().flatten()?;
    let mut asked = s.clone();
    for (group, picks) in &mut asked.picks {
        let mut read = picked(s, group, parts).ok()?.into_iter();
        for pick in picks.iter_mut().filter(|p| p.point.is_none()) {
            let p = read.next()?;
            // (the point as read, on the edge or face itself)
            if p.edge {
                pick.edge = p.at;
            } else {
                pick.face = p.at;
            }
            let index = place_on(pick, parts[p.part].1, &one)?;
            pick.index = Some(index);
            pick.body = Some(parts[a].0.to_owned());
            pick.name = None;
            pick.from_edges = None;
        }
    }
    Some((parts[a].0, asked, one))
}

/// The fillet `s` on two faces of `one` ([`as_one_part`], called `name`) with its legs longer by the gap at the corner, and what
/// the user is told: how far a face ends short of the other one's plane, where that is past what the standard takes untold. `None`
/// where it is not, and past the standard's limit, where the legs stay as asked.
/// shortcut: not for a corner picked by its edges; upgrade when one is asked for across such a gap.
pub(super) fn over_its_gap(s: &WeldSettings, name: &str, one: &Body) -> Option<(WeldSettings, super::WeldNotice)> {
    let line = picked(s, "line", &[(name, one)]).ok()?;
    let [a, b] = line[..] else { return None };
    if a.edge || b.edge {
        return None;
    }
    let (na, nb) = (normal(one, a.index)?, normal(one, b.index)?);
    let edges = one.edge_faces_and_points();
    // how far face `f` reaches along `u`
    let reach = |f: usize, u: P3| {
        let of_face = edges.iter().filter(|(fs, _)| fs.contains(&(f as u32))).flat_map(|(_, ps)| ps);
        of_face.map(|v| dot([v.x, v.y, v.z], u)).fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], t| [lo.min(t), hi.max(t)])
    };
    let gap = (reach(a.index, nb)[0] - dot(b.at?, nb)).max(reach(b.index, na)[0] - dot(a.at?, na));
    // how thick the sheet is, and whether the face is its end
    let sheet = |p: &Picked, n: P3, other: P3| -> Option<(f64, bool)> {
        let [lo, hi] = reach(p.index, vunit(vsub(other, vscale(n, dot(other, n))))?);
        let into = vscale(n, -1.0);
        let behind = one.face_hits_by_ray(vadd(p.at?, vscale(into, TOUCH)), into).ok()?.first()?.distance + TOUCH;
        Some(((hi - lo).min(behind), hi - lo < behind))
    };
    let ((ta, end_a), (tb, end_b)) = (sheet(&a, na, nb)?, sheet(&b, nb, na)?);
    let corner = Family::of(&s.symbol_standard) == Family::Aws && end_a && end_b && ta.max(tb) <= AWS_SHEET_CORNER_MAX;
    let asked = super::fillet_leg(s)?;
    let sizes = Sizes { t: ta.min(tb), a: super::fillet_throat(s), reach: Some(asked), corner, ..Sizes::default() };
    let band = s.tolerance(Joint::Fillet, Deviation::Gap, sizes, super::level(s))?;
    if gap <= band.silent.max(TOUCH) + super::GAP_SLACK || band.refused_past.is_some_and(|past| gap > past + super::GAP_SLACK) {
        return None;
    }
    let mut grown = s.clone();
    let half = ((1.0 - dot(na, nb)) / 2.0).max(0.0).sqrt();
    for (key, more) in [("z", gap), ("z1", gap), ("z2", gap), ("a", gap * half)] {
        if let Some(size) = grown.size.get_mut(key) {
            *size += more;
        }
    }
    let told = FilletNotice::Gap { smallest: gap, largest: gap, band: band.silent, standard: band.source, asked, legs: asked + gap };
    Some((grown, super::WeldNotice::FilletApart(told)))
}

/// Whether the two groove picks of `s` on `one` ([`as_one_part`]) name two sheets' square-cut ends round an
/// open corner, neither end reaching past the other's. A bevelled end is a groove's.
pub(super) fn open_corner(s: &WeldSettings, one: &Body) -> bool {
    let Some(name) = s.picks.get("groove").and_then(|g| g.first()).and_then(|p| p.body.as_deref()) else { return false };
    let Ok(read) = picked(s, "groove", &[(name, one)]) else { return false };
    let [a, b] = read[..] else { return false };
    let [a, b] = seam_edges(one, &a, &b).unwrap_or([a, b]);
    let edges = one.edge_faces_and_points();
    let faces = |p: &Picked| -> Vec<usize> {
        if p.edge { edges.get(p.index).map_or(Vec::new(), |(fs, _)| fs.iter().map(|&f| f as usize).collect()) } else { vec![p.index] }
    };
    // how far face `f` reaches along `u`
    let reach = |f: usize, u: P3| {
        let of_face = edges.iter().filter(|(fs, _)| fs.contains(&(f as u32))).flat_map(|(_, ps)| ps);
        of_face.map(|v| dot([v.x, v.y, v.z], u)).fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], t| [lo.min(t), hi.max(t)])
    };
    // the wall's end, square to the wall's sides beside it
    let end = |f: usize, n: P3, other: P3, at: Option<P3>| {
        let Some((at, u)) = at.zip(vunit(vsub(other, vscale(n, dot(other, n))))) else { return false };
        let [lo, hi] = reach(f, u);
        let mut beside = edges.iter().filter(|(fs, _)| fs.contains(&(f as u32))).flat_map(|(fs, _)| fs).filter(|&&g| g as usize != f);
        let square = beside.all(|&g| normal(one, g as usize).is_none_or(|m| dot(m, n).abs() < 1e-3 || dot(m, u).abs() < 1e-3));
        square && wall_end(one, f, n, hi - lo, at)
    };
    faces(&a).into_iter().any(|fa| {
        faces(&b).into_iter().any(|fb| {
            let Some((na, nb)) = normal(one, fa).zip(normal(one, fb)) else { return false };
            let ([own_a, _], [low_a, far_a]) = (reach(fa, na), reach(fb, na));
            let ([own_b, _], [low_b, far_b]) = (reach(fb, nb), reach(fa, nb));
            let open = low_a > own_a - 1e-6 && far_a > own_a + 1e-6 && low_b > own_b - 1e-6 && far_b > own_b + 1e-6;
            dot(na, nb).abs() < FACING && open && end(fa, na, nb, a.at) && end(fb, nb, na, b.at)
        })
    })
}

/// Whether flat face `face` (outward normal `n`, `wide` across, read near `at`) is the end of a
/// wall, more metal behind it than it is wide, and not the wall's side, a sheet's thickness on
/// open space. A face that cannot be read counts as an end.
pub(super) fn wall_end(body: &Body, face: usize, n: P3, wide: f64, at: P3) -> bool {
    let clear = body.face_point_clear_of_edges(face, at.into(), TOUCH).ok().flatten().map(|p| [p.x, p.y, p.z]);
    // (none from an edge of a small face cut by a large plane)
    let Some(p) = clear.or_else(|| crate::weld_plug::inner_point(body, face)) else { return true };
    let into = vscale(n, -1.0);
    // whether there is that much metal behind `p`, and whether it stops at a face across from this one
    let behind = |p: P3| {
        let hits = body.face_hits_by_ray(vadd(p, vscale(into, TOUCH)), into).ok()?;
        hits.first().map(|hit| (hit.distance + TOUCH > wide, normal(body, hit.face).is_some_and(|m| dot(m, n) < -FACING)))
    };
    // (square to a slanted end the way in climbs, and near the rim it leaves the wall there: asked again from the
    // middle, SM11. A side's stops at the sheet's other side)
    let from_middle = || crate::weld_plug::inner_point(body, face).is_some_and(|q| behind(q).is_none_or(|(deep, _)| deep));
    behind(p).is_none_or(|(deep, across)| deep || (!across && from_middle()))
}

/// Whether the flat `ends` of one part are a groove's: of each, itself or a face it leans to is a root face, and
/// the two look at each other across the root gap (a V or a bevel cut on a rolled sheet's seam).
pub(super) fn grooved(body: &Body, edges: &[(Vec<u32>, Vec<solidcraft_kernel::api::Vec3>)], ends: [usize; 2]) -> bool {
    let of_face = |face: usize| edges.iter().filter(move |(fs, _)| fs.contains(&(face as u32)));
    // (the end is among the faces of its own edges)
    let faces = |end: usize| -> Vec<(usize, P3)> {
        let Some(n) = normal(body, end) else { return Vec::new() };
        let beside = of_face(end).flat_map(|(fs, _)| fs.iter().map(|&f| f as usize));
        beside.filter_map(|f| Some((f, normal(body, f)?))).filter(|&(_, m)| dot(m, n) > LEAN).collect()
    };
    let level = |face: usize, n: P3| of_face(face).flat_map(|(_, ps)| ps).map(|p| dot([p.x, p.y, p.z], n)).fold(f64::INFINITY, f64::min);
    let [a, b] = ends.map(faces);
    a.iter().any(|&(f, n)| {
        b.iter().any(|&(g, m)| {
            let gap = level(g, n) - level(f, n);
            dot(n, m) < -FACING && gap > 0.0 && gap <= DEFAULT_REACH_MM
        })
    })
}

/// Whether flat faces `a` and `b` meet in an edge at least `length` long along `d`: one metal all
/// the way round an inside corner, not two walls.
pub(super) fn one_metal(edges: &[(Vec<u32>, Vec<solidcraft_kernel::api::Vec3>)], [a, b]: [usize; 2], d: P3, length: f64) -> bool {
    edges.iter().filter(|(fs, _)| fs.len() == 2 && fs.contains(&(a as u32)) && fs.contains(&(b as u32))).any(|(_, ps)| {
        let ts = ps.iter().map(|p| dot([p.x, p.y, p.z], d));
        ts.clone().fold(f64::NEG_INFINITY, f64::max) - ts.fold(f64::INFINITY, f64::min) > length - 1e-6
    })
}
