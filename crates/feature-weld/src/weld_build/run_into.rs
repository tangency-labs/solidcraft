//! A bead cut off at a part it runs into ([`super::out_of_parts`]): what counts as running into it,
//! the cut where the kernel refuses the plain one, and the crumb left behind the part.

use solidcraft_kernel::api::{Plane, Vec3};
use solidcraft_kernel::{Body, BoolOp, PointClass, half_space};

use super::{INSIDE_SHARE, TOUCH, arr, box_beyond, boxes_cross, cross, dot, vadd, vscale, vsub, vunit};
use crate::weld_joints::DEFAULT_REACH_MM;

type P3 = [f64; 3];

/// Two directions whose cosine is this near 1 are one.
const ALIKE: f64 = 1e-6;

/// `bead` with what runs inside `part` cut away, a body each side; none where it lies wholly inside.
/// `parts`: all of them, for the roots. And whether anything was cut.
pub(super) fn without(bead: Body, part: &Body, parts: &[(&str, &Body)]) -> (Vec<Body>, bool) {
    // (one body of several pieces, a bead each on crossing webs: the kernel refuses to cut it at a
    // wall one piece runs through and another lies along, B18-7)
    let (mut left, mut cut) = (Vec::new(), false);
    for piece in bead.lumps().unwrap_or_else(|_| vec![bead.clone()]) {
        match cut_off(&piece, part) {
            Some(rest) => {
                cut = true;
                // (by the piece's own root: by the whole bead's, the other joints' stretches went as crumbs, B18-1)
                left.extend(rooted(&piece, rest, part, parts));
            }
            None => left.push(piece),
        }
    }
    if cut { (left, true) } else { (vec![bead], false) }
}

/// What is left of `bead` outside `part`; `None` where it stays whole.
fn cut_off(bead: &Body, part: &Body) -> Option<Vec<Body>> {
    if !boxes_cross(bead, part) {
        return None;
    }
    let shared = match solidcraft_kernel::boolean(bead, part, BoolOp::Intersect) {
        Ok(shared) => shared?,
        Err(_) => return by_its_flats(bead, part),
    };
    if !runs_into(bead, &shared) {
        return None;
    }
    match solidcraft_kernel::boolean(bead, part, BoolOp::Cut) {
        Ok(Some(rest)) => Some(pieces(rest)),
        Ok(None) => Some(Vec::new()),
        Err(_) => by_its_flats(bead, part),
    }
}

/// Whether `bead` shares nothing at all with `part`, as the kernel says: not where it cannot say.
/// shortcut: a hair shared counts as sharing, and the whole weld is asked about that part; measure it
/// against [`INSIDE_SHARE`] here if a timing shows beads left for it.
pub(super) fn shares_nothing(bead: &Body, part: &Body) -> bool {
    !boxes_cross(bead, part) || matches!(solidcraft_kernel::boolean(bead, part, BoolOp::Intersect), Ok(None))
}

fn pieces(body: Body) -> Vec<Body> {
    match body.lumps() {
        Ok(lumps) if !lumps.is_empty() => lumps,
        _ => vec![body],
    }
}

/// Whether `shared`, what `bead` shares with a part, is the bead running into that part. Each piece
/// of it is held against the stretch of the bead it lies on, not the whole: a gusset across a long
/// run is a hair of it (B18-2).
fn runs_into(bead: &Body, shared: &Body) -> bool {
    let (Some(whole), Ok(run)) = (bead.volume_at(1e-9), bead.exact_bounds()) else { return false };
    let long = |size: Vec3| size.x.max(size.y).max(size.z);
    let run = long(run.size());
    pieces(shared.clone()).iter().any(|piece| {
        let (Some(volume), Ok(bounds)) = (piece.volume_at(1e-9), piece.exact_bounds()) else { return false };
        let stretch = whole * (long(bounds.size()) / run).min(1.0);
        volume > INSIDE_SHARE * stretch && (volume >= 0.5 * whole || !along_whole_run(bead, piece) || walled(bead, piece))
    })
}

/// Whether `common`, what `bead` shares with a part, runs the bead's whole length (its box's longest
/// way): the part it lies on, its toe running onto a root radius rising from the flat (item 23: the
/// size kept, as on a flat base), unless a wall stands there ([`walled`]). A web it crosses, or a
/// wall at its end, holds only a stretch.
fn along_whole_run(bead: &Body, common: &Body) -> bool {
    let (Ok(b), Ok(c)) = (bead.exact_bounds(), common.exact_bounds()) else { return false };
    let (b, c) = (b.size(), c.size());
    let spans = [(b.x, c.x), (b.y, c.y), (b.z, c.z)];
    spans.into_iter().max_by(|x, y| x.0.total_cmp(&y.0)).is_some_and(|(run, shared)| shared >= run - 2.0 * TOUCH)
}

/// Whether the part ends in `common` on a flat wall the bead runs into, a slot's or a pocket's
/// (B45-7): a flat face of it that is none of the bead's own, nor looks at one the bead lies on (a
/// part standing a little inside the other).
fn walled(bead: &Body, common: &Body) -> bool {
    let own = flats(bead);
    flats(common).iter().any(|(n, at)| {
        !own.iter().any(|(m, on)| {
            let lean = dot(*n, *m);
            lean < ALIKE - 1.0 || (lean > 1.0 - ALIKE && dot(vsub(*at, *on), *m).abs() <= TOUCH)
        })
    })
}

/// The flat faces of `body`: the way out of each and a point on it.
fn flats(body: &Body) -> Vec<(P3, P3)> {
    let edges = body.edge_faces_and_points();
    (0..body.face_count())
        .filter_map(|f| {
            let normal = body.face_plane_normal(f).ok()??.value;
            let at = edges.iter().find(|(on, _)| on.iter().any(|&g| g as usize == f))?.1.first()?;
            Some((normal, arr(*at)))
        })
        .collect()
}

/// [`cut_off`] where the kernel refuses the plain cut (a shaped end that just reaches the part's far
/// face, B18-4, B42-2): the bead split along the planes of the part's flat faces and the pieces inside
/// the part left out. `None` where a face of the part beside the bead is not flat, a split is refused
/// too, or nothing lies inside.
fn by_its_flats(bead: &Body, part: &Body) -> Option<Vec<Body>> {
    let [outside, inside] = split_by_flats(bead, part)?;
    (!inside.is_empty()).then(|| rejoined(outside))
}

/// The pieces of `bead` along the planes of the part's flat faces: those outside `part`, and those inside it. `None`
/// where a face of the part beside the bead is not flat, or a split is refused.
pub(super) fn split_by_flats(bead: &Body, part: &Body) -> Option<[Vec<Body>; 2]> {
    let bounds = bead.exact_bounds().ok()?;
    let (lo, hi) = (arr(bounds.min), arr(bounds.max));
    let edges = part.edge_faces_and_points();
    // (every face looked at before the first split: one that is not flat makes the splits for nothing)
    let mut planes: Vec<(P3, P3)> = Vec::new();
    for f in 0..part.face_count() {
        let own = edges.iter().filter(|(on, _)| on.iter().any(|&g| g as usize == f));
        let rim: Vec<P3> = own.flat_map(|(_, points)| points.iter().map(|p| arr(*p))).collect();
        let beside = (0..3).all(|k| {
            let low = rim.iter().map(|p| p[k]).fold(f64::INFINITY, f64::min);
            let high = rim.iter().map(|p| p[k]).fold(f64::NEG_INFINITY, f64::max);
            low <= hi[k] + TOUCH && high >= lo[k] - TOUCH
        });
        // (a face with no edge, a ball's, is not flat)
        if !rim.is_empty() && !beside {
            continue;
        }
        let normal = part.face_plane_normal(f).ok()??.value;
        planes.push((*rim.first()?, normal));
    }
    let mut cells = vec![bead.clone()];
    for (at, normal) in planes {
        let mut next = Vec::new();
        for cell in cells {
            next.extend(split(cell, at, normal)?);
        }
        cells = next;
    }
    let (mut outside, mut inside) = (Vec::new(), Vec::new());
    for cell in cells {
        match part.classify_point(Vec3::from(point_in(&cell)?)) {
            Ok(PointClass::Inside) => inside.push(cell),
            Ok(PointClass::Outside) => outside.push(cell),
            _ => return None,
        }
    }
    Some([outside, inside])
}

/// `cell` in its pieces each side of the plane through `at` square to `normal`; whole where it does
/// not reach past the plane both ways.
fn split(cell: Body, at: P3, normal: P3) -> Option<Vec<Body>> {
    let points: Vec<P3> = cell.edge_faces_and_points().iter().flat_map(|(_, points)| points.iter().map(|p| arr(*p))).collect();
    let off = |p: &P3| dot(vsub(*p, at), normal);
    let least = points.iter().map(off).fold(f64::INFINITY, f64::min);
    let most = points.iter().map(off).fold(f64::NEG_INFINITY, f64::max);
    if least >= -TOUCH || most <= TOUCH {
        return Some(vec![cell]);
    }
    let first = *points.first()?;
    let level = if normal[0].abs() < 0.5 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
    let x = vunit(cross(normal, level))?;
    let plane = Plane { origin: Vec3::from(vsub(first, vscale(normal, off(&first)))), x: Vec3::from(x), y: Vec3::from(cross(normal, x)) };
    let mut halves = Vec::new();
    for positive in [true, false] {
        halves.extend(pieces(half_space(&cell, &plane, positive).ok()?.0?));
    }
    Some(halves)
}

/// A point inside `cell`: the middle of its edges' points, or of a stretch of a line through that.
fn point_in(cell: &Body) -> Option<P3> {
    let points: Vec<P3> = cell.edge_faces_and_points().iter().flat_map(|(_, points)| points.iter().map(|p| arr(*p))).collect();
    let middle = vscale(points.iter().fold([0.0; 3], |sum, p| vadd(sum, *p)), 1.0 / points.len().max(1) as f64);
    let within = |p: &P3| cell.classify_point(Vec3::from(*p)).is_ok_and(|class| class == PointClass::Inside);
    if within(&middle) {
        return Some(middle);
    }
    let far = 2.0 * cell.size();
    [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].into_iter().find_map(|way| {
        let mut hits = cell.face_hits_by_ray(vsub(middle, vscale(way, far)), way).ok()?;
        hits.sort_by(|a, b| a.distance.total_cmp(&b.distance));
        hits.windows(2).map(|pair| vscale(vadd(pair[0].point, pair[1].point), 0.5)).find(within)
    })
}

/// `cells` with those that lie face to face one again; two the kernel does not unite stay apart.
pub(super) fn rejoined(cells: Vec<Body>) -> Vec<Body> {
    let mut out: Vec<Body> = Vec::new();
    for mut cell in cells {
        let mut k = 0;
        while k < out.len() {
            match solidcraft_kernel::boolean(&out[k], &cell, BoolOp::Union) {
                Ok(Some(one)) if one.material_region_count() == 1 => {
                    out.swap_remove(k);
                    cell = one;
                    k = 0;
                }
                _ => k += 1,
            }
        }
        out.push(cell);
    }
    out
}

/// `left`, the pieces of `bead`, without those that hold nothing of its root: what the bead's
/// thickness leaves behind a part standing at an angle on the joint's end (B42-5). All of them where
/// no root is read or none holds any. `cut`: the part cut out of the bead. A bead along a foot of that part
/// too, one with the one it cuts off, holds the whole root it has there and is no crumb (#46272).
fn rooted(bead: &Body, left: Vec<Body>, cut: &Body, parts: &[(&str, &Body)]) -> Vec<Body> {
    if left.len() < 2 {
        return left;
    }
    // the root: the bead's edges that lie on two parts, neither of them the one cut out where there are
    // such (its back corner may stand flush with the bead's end, up the wall there); else on any two
    let on = |p: P3, own: bool| {
        let parts = parts.iter().filter(|(_, part)| own || !std::ptr::eq(*part, cut));
        // (a part whose box is well clear of the point does not have it on its skin: not asked)
        let near = parts.filter(|(_, part)| !box_beyond(part, p, DEFAULT_REACH_MM));
        near.filter(|(_, part)| part.classify_point(Vec3::from(p)).is_ok_and(|class| class == PointClass::OnBoundary)).count()
    };
    let lines = |body: &Body| -> Vec<Vec<P3>> {
        let all = body.edge_faces_and_points().into_iter().map(|(_, points)| points.into_iter().map(arr).collect::<Vec<P3>>());
        all.filter(|line| line.len() > 1).collect()
    };
    let roots_on = |own: bool| -> Vec<Vec<P3>> { lines(bead).into_iter().filter(|line| on(middle_of(line), own) > 1).collect() };
    let mut roots = roots_on(false);
    if roots.is_empty() {
        roots = roots_on(true);
    }
    // (`Body::edge_faces_and_points` runs its lines a thousandth of the body off a curved edge)
    let chord = (bead.size() * 1e-3).max(TOUCH);
    let long = |line: &[P3]| -> f64 { line.windows(2).map(|w| length(vsub(w[1], w[0]))).sum() };
    let holds = |piece: &Body| {
        lines(piece).iter().any(|line| {
            roots.iter().any(|root| {
                let near = if root.len() == 2 { TOUCH } else { chord };
                long(line) > 4.0 * near && [line[0], middle_of(line), line[line.len() - 1]].iter().all(|p| off_line(*p, root) <= near)
            })
        })
    };
    let held: Vec<bool> = left.iter().map(holds).collect();
    if !held.contains(&true) || !held.contains(&false) {
        return left;
    }
    let at_cut = roots_at_cut(bead, cut, parts);
    // (all of such a root, and the piece may run on past it, where the bead cut off was: of a bead's end that
    // stands on the part a crumb has a bit)
    let whole = |piece: &Body| {
        lines(piece).iter().any(|line| {
            at_cut.iter().any(|root| {
                let near = if root.len() == 2 && line.len() == 2 { TOUCH } else { chord };
                long(root) > 4.0 * near && [root[0], middle_of(root), root[root.len() - 1]].iter().all(|p| off_line(*p, line) <= near)
            })
        })
    };
    left.into_iter().zip(held).filter_map(|(piece, held)| (held || whole(&piece)).then_some(piece)).collect()
}

/// The edges of `bead` along a foot of the part `cut`: one of the two faces there lies on that part, the other on
/// another one. Not where the bead's end only stands flush with the part's corner: that end lies on no part.
fn roots_at_cut(bead: &Body, cut: &Body, parts: &[(&str, &Body)]) -> Vec<Vec<P3>> {
    let edges: Vec<(Vec<u32>, Vec<P3>)> =
        bead.edge_faces_and_points().into_iter().map(|(on, points)| (on, points.into_iter().map(arr).collect())).collect();
    let lies = |part: &Body, p: P3| {
        !box_beyond(part, p, DEFAULT_REACH_MM) && part.classify_point(Vec3::from(p)).is_ok_and(|class| class == PointClass::OnBoundary)
    };
    let others = || parts.iter().map(|(_, part)| *part).filter(|part| !std::ptr::eq(*part, cut));
    let mut roots = Vec::new();
    for (i, (faces, line)) in edges.iter().enumerate() {
        let &[f, g] = &faces[..] else { continue };
        if line.len() < 2 || f == g || !lies(cut, middle_of(line)) {
            continue;
        }
        // (a face lies on a part that another of its edges lies on too)
        let on = |face: u32, part: &Body| {
            let mut more = edges.iter().enumerate().filter(|(k, (on, line))| *k != i && on.contains(&face) && line.len() > 1);
            more.any(|(_, (_, line))| lies(part, middle_of(line)))
        };
        let mut along = others().filter(|part| lies(part, middle_of(line)));
        if along.any(|part| (on(f, cut) && on(g, part)) || (on(g, cut) && on(f, part))) {
            roots.push(line.clone());
        }
    }
    roots
}

pub(super) fn length(v: P3) -> f64 {
    dot(v, v).sqrt()
}

/// The point halfway along `line` (two points or more).
pub(super) fn middle_of(line: &[P3]) -> P3 {
    if let [a, b] = line { vscale(vadd(*a, *b), 0.5) } else { line[line.len() / 2] }
}

/// How far `p` lies off the straight stretches of `line`.
pub(super) fn off_line(p: P3, line: &[P3]) -> f64 {
    line.windows(2)
        .map(|w| {
            let (along, to) = (vsub(w[1], w[0]), vsub(p, w[0]));
            let t = if dot(along, along) > 0.0 { (dot(to, along) / dot(along, along)).clamp(0.0, 1.0) } else { 0.0 };
            length(vsub(to, vscale(along, t)))
        })
        .fold(f64::INFINITY, f64::min)
}
