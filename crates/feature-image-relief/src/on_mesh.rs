//! A relief on a mesh body: it has triangles rather than faces, so the image is laid along the
//! direction it faces at the centre (as [`Mapping::Project`] lays it on a solid's face), onto the
//! patch of triangles round the centre that faces that way. Those triangles are cut finer where
//! the image has detail (each cut halves a triangle's longest side, and its neighbour's, so the
//! mesh stays closed and its triangles keep their shape), and their points then move by the
//! image's level under them: along that direction when projected, along the surface's own
//! normals when wrapped. The points the shape does not need are then taken out (`thin`), but none
//! of the body's own that the image did not raise. The patch's border points stay, so it still meets the rest of the body;
//! a relief's own mesh body takes another relief the same way.

use std::collections::{BTreeSet, HashMap};

use cad_values::Vec3;
use solidcraft_kernel::body::Body;

use crate::border::Border;
use crate::map::{cross, dot, unit, upright};
use crate::picture::Picture;
use crate::{Laid, Mapping, Relief, ReliefError, Under, go_on, within};

/// A triangle faces the image's way when its normal leans toward it by more than this (cosine):
/// a side square to it (a box's) takes none of the image.
const FACING: f64 = 1e-3;

/// The most rounds of cutting: each halves the longest sides, so this is far finer than any
/// resolution asks of a body of any size.
const ROUNDS: usize = 48;

/// How many times the way the image faces is weighed again by how near each triangle leans to it.
const LEAN_ROUNDS: usize = 4;

/// A side is cut when it is longer than the size asked at it.
pub(crate) const CUT: f64 = 1.0;

/// Where the image lies on a mesh body: the centre on its triangles, the way the patch round it
/// faces, and the image's x there.
pub(crate) struct MeshFrame {
    pub(crate) centre: Vec3,
    pub(crate) normal: Vec3,
    pub(crate) x: Vec3,
    /// The triangle the centre is on.
    pub(crate) start: usize,
}

fn corners(ps: &[Vec3], t: &[u32; 3]) -> Option<(Vec3, Vec3, Vec3)> {
    Some((*ps.get(t[0] as usize)?, *ps.get(t[1] as usize)?, *ps.get(t[2] as usize)?))
}

/// The point of triangle `abc` nearest `p`.
pub(crate) fn nearest_on(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Vec3 {
    // By the triangle's regions (vertex, side, inside), as in Ericson's Real-Time Collision
    // Detection, section 5.1.5.
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (dot(ab, ap), dot(ac, ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = p - b;
    let (d3, d4) = (dot(ab, bp), dot(ac, bp));
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return a + ab * (d1 / (d1 - d3));
    }
    let cp = p - c;
    let (d5, d6) = (dot(ab, cp), dot(ac, cp));
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return a + ac * (d2 / (d2 - d6));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        return b + (c - b) * ((d4 - d3) / ((d4 - d3) + (d5 - d6)));
    }
    let denom = va + vb + vc;
    if !(denom.abs() > 0.0) {
        return a;
    }
    a + ab * (vb / denom) + ac * (vc / denom)
}

/// The area of the triangle `corners` (unit normal `n`) within `reach` of `centre`: the ball cuts
/// its plane in a disc, and the triangle's share of the disc is summed over its sides, each with
/// the disc's middle (a triangle where the side runs inside the disc, a sector where it does not).
fn area_within(corners: [Vec3; 3], n: Vec3, centre: Vec3, reach: f64) -> f64 {
    let off = dot(corners[0] - centre, n);
    let r2 = reach * reach - off * off;
    if !(r2 > 0.0) {
        return 0.0;
    }
    let middle = centre + n * off;
    let [a, b, c] = corners.map(|p| p - middle);
    // Twice the signed area between the middle and the side from `p` to `q`, within the disc.
    let turn = |p: Vec3, q: Vec3| dot(cross(p, q), n);
    let sector = |p: Vec3, q: Vec3| r2 * turn(p, q).atan2(dot(p, q));
    let side = |p: Vec3, q: Vec3| -> f64 {
        let d = q - p;
        let (l2, pd) = (dot(d, d), dot(p, d));
        let disc = pd * pd - l2 * (dot(p, p) - r2);
        if !(l2 > 0.0 && disc > 0.0) {
            return sector(p, q);
        }
        // Where the side's line enters and leaves the disc, along it.
        let (enter, leave) = ((-pd - disc.sqrt()) / l2, (-pd + disc.sqrt()) / l2);
        if enter >= 1.0 || leave <= 0.0 {
            return sector(p, q);
        }
        let (s, e) = (if enter > 0.0 { p + d * enter } else { p }, if leave < 1.0 { p + d * leave } else { q });
        let before = if enter > 0.0 { sector(p, s) } else { 0.0 };
        let after = if leave < 1.0 { sector(e, q) } else { 0.0 };
        before + turn(s, e) + after
    };
    ((side(a, b) + side(b, c) + side(c, a)) / 2.0).max(0.0)
}

/// Each triangle's sides keyed by their two points, the lower first, with the triangles on them.
fn sides(triangles: &[[u32; 3]]) -> HashMap<(u32, u32), Vec<usize>> {
    let mut map: HashMap<(u32, u32), Vec<usize>> = HashMap::with_capacity(triangles.len() * 3 / 2);
    for (i, t) in triangles.iter().enumerate() {
        for k in 0..3 {
            map.entry(key(t[k], t[(k + 1) % 3])).or_default().push(i);
        }
    }
    map
}

fn key(a: u32, b: u32) -> (u32, u32) {
    if a < b { (a, b) } else { (b, a) }
}

/// The triangles reached from `start` across shared sides through triangles that `keep` takes.
fn patch(triangles: &[[u32; 3]], sides: &HashMap<(u32, u32), Vec<usize>>, start: usize, mut keep: impl FnMut(usize) -> bool) -> Vec<bool> {
    let mut inside = vec![false; triangles.len()];
    let mut stack = vec![start];
    if let Some(s) = inside.get_mut(start) {
        *s = true;
    }
    while let Some(t) = stack.pop() {
        let Some(tri) = triangles.get(t) else { continue };
        for k in 0..3 {
            for &u in sides.get(&key(tri[k], tri[(k + 1) % 3])).into_iter().flatten() {
                if inside.get(u).copied() == Some(false) && keep(u) {
                    if let Some(s) = inside.get_mut(u) {
                        *s = true;
                    }
                    stack.push(u);
                }
            }
        }
    }
    inside
}

/// A triangle off the line the image's centre is looked for along ([`centre_on`]) takes it only
/// when it faces within 60° of the way the image did (cosine): never a box's side for its top.
const STILL_FACING: f64 = 0.5;

/// The point of the mesh an image is centred at, and its triangle. With no `facing`, the point
/// nearest `anchor`. With one, the point nearest `anchor` on the line through it along `facing`
/// where the mesh faces that way: a body grown taller or lower under the image keeps it in its
/// place on the same side, however near another side has come to `anchor`. Where the line meets no
/// such triangle (the body no longer reaches there), the nearest point of those that still face
/// about that way.
fn centre_on(positions: &[Vec3], triangles: &[[u32; 3]], anchor: Vec3, facing: Option<Vec3>) -> Option<(usize, Vec3)> {
    let Some(way) = facing.and_then(unit) else {
        return nearest(positions, triangles, anchor, |_| true);
    };
    let mut best: Option<(f64, usize, Vec3)> = None;
    for (i, t) in triangles.iter().enumerate() {
        let Some((a, b, c)) = corners(positions, t) else { continue };
        let n = cross(b - a, c - a);
        let lean = dot(n, way);
        if !(lean > FACING * dot(n, n).sqrt()) {
            continue;
        }
        // Which side of each of the triangle's sides the line passes, as a share of the triangle:
        // on a shared side both its triangles take it.
        let within = |p: Vec3, q: Vec3| dot(cross(q - p, anchor - p), way) >= -1e-9 * lean;
        if !(within(a, b) && within(b, c) && within(c, a)) {
            continue;
        }
        let along = dot(a - anchor, n) / lean;
        if along.is_finite() && best.is_none_or(|(d, _, _)| along.abs() < d) {
            best = Some((along.abs(), i, anchor + way * along));
        }
    }
    best.map(|(_, i, p)| (i, p)).or_else(|| nearest(positions, triangles, anchor, |n| dot(n, way) > STILL_FACING))
}

/// The point nearest `anchor` of the triangles whose unit normal `takes` takes, and its triangle.
fn nearest(positions: &[Vec3], triangles: &[[u32; 3]], anchor: Vec3, takes: impl Fn(Vec3) -> bool) -> Option<(usize, Vec3)> {
    let mut best: Option<(f64, usize, Vec3)> = None;
    for (i, t) in triangles.iter().enumerate() {
        let Some((a, b, c)) = corners(positions, t) else { continue };
        let q = nearest_on(anchor, a, b, c);
        let d = dot(q - anchor, q - anchor);
        if d.is_finite() && best.is_none_or(|(bd, _, _)| d < bd) && unit(cross(b - a, c - a)).is_none_or(&takes) {
            best = Some((d, i, q));
        }
    }
    best.map(|(_, i, q)| (i, q))
}

/// The frame of an image `width` wide centred at the point of the mesh [`centre_on`] finds for
/// `anchor` and `facing`, turned by
/// `angle`: the way it faces is the way most of the surface within half its width of the centre
/// faces (of the triangles facing within a right angle of the one there, each by its area within
/// it), so an earlier relief's walls under it do not tip it.
pub(crate) fn mesh_frame(
    positions: &[Vec3],
    triangles: &[[u32; 3]],
    anchor: Vec3,
    angle: f64,
    width: f64,
    facing: Option<Vec3>,
) -> Result<MeshFrame, ReliefError> {
    let Some((start, centre)) = centre_on(positions, triangles, anchor, facing) else {
        return Err(ReliefError::Input("no part of the mesh body faces the way the image did; pick its place again".into()));
    };
    let normal_of = |t: usize| -> Option<Vec3> {
        let (a, b, c) = corners(positions, triangles.get(t)?)?;
        Some(cross(b - a, c - a))
    };
    let first =
        normal_of(start).and_then(unit).ok_or_else(|| ReliefError::Input("the mesh has no direction at the image's centre; move it".into()))?;
    let reach = (width / 2.0).max(0.0);
    // A triangle's normal, as long as its area within reach: a large one whose middle is far off
    // still counts for what lies there.
    let reached = |t: usize| -> Option<Vec3> {
        let (a, b, c) = corners(positions, triangles.get(t)?)?;
        let n = unit(cross(b - a, c - a))?;
        let area = area_within([a, b, c], n, centre, reach);
        (area > 0.0).then(|| n * area)
    };
    let sides = sides(triangles);
    let round = patch(triangles, &sides, start, |t| reached(t).is_some_and(|n| dot(n, first) > 0.0));
    // The way most of the area faces: the triangles' normals averaged, then again weighed by how
    // near each leans to that average (to the 64th power), so walls standing across it (an
    // earlier relief's, cut through by the circle) count for next to nothing.
    let around: Vec<Vec3> = round.iter().enumerate().filter(|(_, on)| **on).filter_map(|(t, _)| reached(t)).collect();
    let mut normal = unit(around.iter().fold(Vec3::new(0.0, 0.0, 0.0), |s, n| s + *n)).unwrap_or(first);
    for _ in 0..LEAN_ROUNDS {
        let leaned = around.iter().fold(Vec3::new(0.0, 0.0, 0.0), |s, n| {
            let lean = unit(*n).map_or(0.0, |u| dot(u, normal).max(0.0));
            s + *n * lean.powi(64)
        });
        normal = unit(leaned).unwrap_or(normal);
    }
    let want = upright(normal).ok_or_else(|| ReliefError::Input("the mesh has no direction at the image's centre; move it".into()))?;
    let x = want * angle.cos() + cross(normal, want) * angle.sin();
    Ok(MeshFrame { centre, normal, x, start })
}

/// Lays `image` on the mesh body `body` as `r` asks (see the module's comment), its steep walls'
/// triangles at most `finer` times finer than the resolution.
pub(crate) fn lay_on_mesh(body: &Body, image: &crate::Grey, r: &Relief, finer: f64) -> Result<Laid, ReliefError> {
    let Some((positions, triangles)) = body.triangle_mesh() else {
        return Err(ReliefError::Input("the body has no triangles".into()));
    };
    let frame = mesh_frame(positions, triangles, r.anchor, r.angle, r.width, r.facing)?;
    let (n0, x) = (frame.normal, frame.x);
    let y = cross(n0, x);
    let xy = |p: Vec3| [dot(p - frame.centre, x), dot(p - frame.centre, y)];
    let (w, h) = (image.width() as f64, image.height() as f64);
    let picture = Picture::new(image, r, r.width, r.width * h / w, finer);

    let bodys_own = positions.len();
    let mut positions = positions.to_vec();
    let mut triangles = triangles.to_vec();
    let normal_of = |ps: &[Vec3], t: &[u32; 3]| corners(ps, t).map(|(a, b, c)| cross(b - a, c - a));
    let sides0 = sides(&triangles);
    let mut region = patch(&triangles, &sides0, frame.start, |t| {
        triangles.get(t).and_then(|tri| normal_of(&positions, tri)).and_then(unit).is_some_and(|n| dot(n, n0) > FACING)
    });
    // The patch's border: its sides to the rest of the body, whose points stay.
    let within_patch = |t: &usize| region.get(*t).copied().unwrap_or(false);
    let mut rim: Vec<(u32, u32)> =
        sides0.iter().filter(|(_, on)| on.iter().any(within_patch) && !on.iter().all(within_patch)).map(|(side, _)| *side).collect();
    rim.sort_unstable();
    let lines: Vec<[Vec3; 2]> = rim.iter().filter_map(|&(a, b)| Some([*positions.get(a as usize)?, *positions.get(b as usize)?])).collect();
    let border = Border::new(&lines, r, finer, |p| Some(picture.level(xy(p))));
    drop(sides0);
    // The surface's own normals at the patch's points, for a wrapped image: each point's
    // triangles' normals weighed by their areas; a point added on a side takes its ends'.
    let mut normals = vec![Vec3::new(0.0, 0.0, 0.0); positions.len()];
    if r.mapping == Mapping::Wrap {
        for (t, tri) in triangles.iter().enumerate() {
            if !region.get(t).copied().unwrap_or(false) {
                continue;
            }
            let Some(n) = normal_of(&positions, tri) else { continue };
            for &i in tri {
                if let Some(v) = normals.get_mut(i as usize) {
                    *v += n;
                }
            }
        }
    }

    // Cut the patch finer where the image asks it: each round marks the sides longer than the
    // size asked at them, and then, so that triangles keep their shape, the longest side of every
    // triangle with a marked side; each marked side is halved, on both its triangles.
    if picture.has_detail() || !border.is_level() {
        let size_at = |p: Vec3| picture.size(xy(p)).min(border.size(p));
        for _ in 0..ROUNDS {
            let sides = sides(&triangles);
            let len = |a: u32, b: u32| -> f64 {
                match (positions.get(a as usize), positions.get(b as usize)) {
                    (Some(&p), Some(&q)) => dot(q - p, q - p).sqrt(),
                    _ => 0.0,
                }
            };
            let longest = |t: &[u32; 3]| -> (u32, u32) {
                let mut best = (key(t[0], t[1]), len(t[0], t[1]));
                for k in 1..3 {
                    let l = len(t[k], t[(k + 1) % 3]);
                    if l > best.1 {
                        best = (key(t[k], t[(k + 1) % 3]), l);
                    }
                }
                best.0
            };
            // In order, so the points added come in the same order every time.
            let mut marked: BTreeSet<(u32, u32)> = BTreeSet::new();
            for (t, tri) in triangles.iter().enumerate() {
                if !region.get(t).copied().unwrap_or(false) {
                    continue;
                }
                for k in 0..3 {
                    let (a, b) = (tri[k], tri[(k + 1) % 3]);
                    let (Some(&p), Some(&q)) = (positions.get(a as usize), positions.get(b as usize)) else { continue };
                    let asked = size_at(p).min(size_at(q)).min(size_at((p + q) * 0.5));
                    if asked.is_finite() && asked > 0.0 && dot(q - p, q - p).sqrt() > CUT * asked {
                        marked.insert(key(a, b));
                    }
                }
            }
            if marked.is_empty() {
                break;
            }
            let mut stack: Vec<(u32, u32)> = marked.iter().copied().collect();
            while let Some(s) = stack.pop() {
                for &t in sides.get(&s).into_iter().flatten() {
                    if let Some(tri) = triangles.get(t) {
                        let l = longest(tri);
                        if marked.insert(l) {
                            stack.push(l);
                        }
                    }
                }
            }
            // A point at the middle of each marked side.
            let mut mids: HashMap<(u32, u32), u32> = HashMap::with_capacity(marked.len());
            for &(a, b) in &marked {
                let (Some(&p), Some(&q)) = (positions.get(a as usize), positions.get(b as usize)) else { continue };
                let n = (normals.get(a as usize).copied().and_then(unit), normals.get(b as usize).copied().and_then(unit));
                let Ok(i) = u32::try_from(positions.len()) else {
                    return Err(ReliefError::TooFine);
                };
                positions.push((p + q) * 0.5);
                normals.push(match n {
                    (Some(m), Some(k)) => m + k,
                    (Some(m), None) | (None, Some(m)) => m,
                    (None, None) => Vec3::new(0.0, 0.0, 0.0),
                });
                mids.insert((a, b), i);
            }
            let mut cut = Vec::with_capacity(triangles.len() * 2);
            let mut cut_region = Vec::with_capacity(triangles.len() * 2);
            for (t, tri) in triangles.iter().enumerate() {
                let inside = region.get(t).copied().unwrap_or(false);
                let before = cut.len();
                halve(*tri, &positions, &mids, &mut cut);
                cut_region.resize(cut_region.len() + cut.len() - before, inside);
            }
            triangles = cut;
            region = cut_region;
            within(triangles.len(), r, true)?;
            go_on()?;
        }
    }
    within(triangles.len(), r, true)?;

    // The patch's points move; its border points (on a triangle outside it too) stay.
    let n = positions.len();
    let (mut on_patch, mut elsewhere) = (vec![false; n], vec![false; n]);
    for (tri, &inside) in triangles.iter().zip(&region) {
        let marks = if inside { &mut on_patch } else { &mut elsewhere };
        for &i in tri {
            if let Some(m) = marks.get_mut(i as usize) {
                *m = true;
            }
        }
    }
    let under = (0..n)
        .map(|i| {
            if !on_patch.get(i).copied().unwrap_or(false) || elsewhere.get(i).copied().unwrap_or(true) {
                return None;
            }
            let way = match r.mapping {
                Mapping::Project => n0,
                Mapping::Wrap => normals.get(i).copied().and_then(unit)?,
            };
            Some(Under { way, level: picture.level(xy(*positions.get(i)?)) })
        })
        .collect();
    let part = region.iter().map(|&inside| u32::from(!inside)).collect();
    Ok(Laid { positions, triangles, part, under, bodys_own, along: (r.mapping == Mapping::Project).then_some(n0) })
}

/// Triangle `t` cut at the middles of its marked sides (`mids`), the longest marked side first, so
/// each piece is cut again at its own marked side: every marked side is halved, and each piece
/// keeps `t`'s winding.
fn halve(t: [u32; 3], positions: &[Vec3], mids: &HashMap<(u32, u32), u32>, out: &mut Vec<[u32; 3]>) {
    let len = |a: u32, b: u32| -> f64 {
        match (positions.get(a as usize), positions.get(b as usize)) {
            (Some(&p), Some(&q)) => dot(q - p, q - p),
            _ => 0.0,
        }
    };
    let mut pick: Option<(usize, u32, f64)> = None;
    for k in 0..3 {
        let (a, b) = (t[k], t[(k + 1) % 3]);
        if let Some(&m) = mids.get(&key(a, b)) {
            let l = len(a, b);
            if pick.is_none_or(|(_, _, best)| l > best) {
                pick = Some((k, m, l));
            }
        }
    }
    let Some((k, m, _)) = pick else {
        out.push(t);
        return;
    };
    let (a, b, c) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
    // The pieces' sides on `t`'s are `a`-`m`, `m`-`b` (new, never marked), `b`-`c` and `c`-`a`.
    halve([a, m, c], positions, mids, out);
    halve([m, b, c], positions, mids, out);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A triangle's area within a ball: all of it when the ball holds it; the plane's whole disc
    /// when it holds the disc (3 above the plane of a ball of 5: radius 4, 16π); half of that when
    /// a side runs through the disc's middle; a quarter at a right-angled corner there; none when
    /// the ball stops short of the plane, or of the triangle.
    #[test]
    fn a_triangles_area_within_a_ball() {
        let v = Vec3::new;
        let up = v(0.0, 0.0, 1.0);
        let pi = std::f64::consts::PI;
        let large = [v(-100.0, -100.0, 0.0), v(100.0, -100.0, 0.0), v(0.0, 200.0, 0.0)];
        let half = [v(-100.0, 0.0, 0.0), v(100.0, 0.0, 0.0), v(0.0, 100.0, 0.0)];
        let quarter = [v(0.0, 0.0, 0.0), v(100.0, 0.0, 0.0), v(0.0, 100.0, 0.0)];
        let small = [v(0.0, 0.0, 0.0), v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0)];
        let beside = small.map(|p| p + v(50.0, 0.0, 0.0));
        for (t, z, want) in
            [(large, 3.0, 16.0 * pi), (half, 3.0, 8.0 * pi), (quarter, 3.0, 4.0 * pi), (small, 3.0, 0.5), (large, 5.5, 0.0), (beside, 0.0, 0.0)]
        {
            let got = area_within(t, up, v(0.0, 0.0, z), 5.0);
            assert!((got - want).abs() < 1e-9, "{got}, not {want}");
        }
    }
}
