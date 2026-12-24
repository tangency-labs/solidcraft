//! The wall of a flat-faced sheet, as flat polygons: what thickening a sheet of flat faces
//! creased along straight edges makes, worked out exactly.
//!
//! Each face moves along its normal, and two faces meeting at a crease stay mitred on the line
//! where their offset planes meet. A face's rim is walled in the plane square to the face through
//! that edge. Where a crease leans against the rims, the two faces' rim walls reach the mitre
//! line at different points: the wall is closed there by the flat triangle between the crease's
//! end and the two points (tangency-labs/solidcraft#38581).

/// One flat face of a sheet.
pub struct SheetFace {
    /// Its corners, as indices into the sheet's points, in the order its one loop passes them.
    pub corners: Vec<usize>,
    /// Its normal, of any length: the side a positive thickness grows to.
    pub normal: [f64; 3],
}

/// Lengths below this are the same place.
const SAME: f64 = 1e-6;

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    let [x, y, z] = a;
    let [u, v, w] = b;
    [x - u, y - v, z - w]
}

fn along(a: [f64; 3], d: [f64; 3], s: f64) -> [f64; 3] {
    let [x, y, z] = a;
    let [u, v, w] = d;
    [x + u * s, y + v * s, z + w * s]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    let [x, y, z] = a;
    let [u, v, w] = b;
    x * u + y * v + z * w
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    let [x, y, z] = a;
    let [u, v, w] = b;
    [y * w - z * v, z * u - x * w, x * v - y * u]
}

fn length(a: [f64; 3]) -> f64 {
    crate::det::sqrt(dot(a, a))
}

fn unit(a: [f64; 3]) -> Option<[f64; 3]> {
    let l = length(a);
    (l > SAME).then(|| along([0.0; 3], a, 1.0 / l))
}

/// The corner `step` places on from place `i` of a loop.
fn at(corners: &[usize], i: usize, step: usize) -> Option<usize> {
    corners.get((i + step) % corners.len().max(1)).copied()
}

/// The face other than `face` that has the edge between the points `a` and `b`, run from `b` to
/// `a` (faces turned to one side run a shared edge opposite ways): `Some(None)` for a rim edge,
/// `None` for an edge of three faces or of two that disagree.
fn neighbour(loops: &[Vec<usize>], face: usize, a: usize, b: usize) -> Option<Option<usize>> {
    let mut found = None;
    for (g, corners) in loops.iter().enumerate() {
        if g == face {
            continue;
        }
        for i in 0..corners.len() {
            let (from, to) = (at(corners, i, 0)?, at(corners, i, 1)?);
            if (from, to) == (b, a) {
                if found.is_some() {
                    return None;
                }
                found = Some(g);
            } else if (from, to) == (a, b) {
                return None;
            }
        }
    }
    Some(found)
}

/// The faces of the solid that thickening the sheet `faces` by `thickness` makes (negative:
/// against the normals), or half of it each way when `symmetric`: flat polygons that close up,
/// each as its corners in order (their winding is for the sewing to settle).
///
/// `None` for a sheet this does not prove: a face that is not convex, an edge of three faces, a
/// corner of three faces, faces turned to opposite sides, a crease folded nearly back on itself
/// or running along a rim, a thickness that turns an edge round or uses up a crease, or faces
/// that share no edge coming within each other's boxes.
#[must_use]
pub fn thickened_sheet(
    points: &[[f64; 3]],
    faces: &[SheetFace],
    thickness: f64,
    symmetric: bool,
) -> Option<Vec<Vec<[f64; 3]>>> {
    if !thickness.is_finite() || thickness.abs() <= SAME {
        return None;
    }
    let (low, high) = if symmetric {
        (-0.5 * thickness.abs(), 0.5 * thickness.abs())
    } else {
        (0.0, thickness)
    };
    let faces = faces
        .iter()
        .map(|face| {
            Some(SheetFace {
                corners: face.corners.clone(),
                normal: unit(face.normal)?,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    let point = |i: usize| points.get(i).copied();
    // Each loop turned counter-clockwise about its normal, and convex.
    let mut loops = Vec::new();
    for face in &faces {
        let mut corners = face.corners.clone();
        let n = corners.len();
        if n < 3 {
            return None;
        }
        let first = point(at(&corners, 0, 0)?)?;
        let mut area = 0.0;
        for i in 0..n {
            let (a, b) = (point(at(&corners, i, 0)?)?, point(at(&corners, i, 1)?)?);
            if dot(sub(a, first), face.normal).abs() > SAME {
                return None;
            }
            area += dot(cross(sub(a, first), sub(b, first)), face.normal);
        }
        if area < 0.0 {
            corners.reverse();
        }
        for i in 0..n {
            let (a, b, c) = (
                point(at(&corners, i, 0)?)?,
                point(at(&corners, i, 1)?)?,
                point(at(&corners, i, 2)?)?,
            );
            if dot(cross(unit(sub(b, a))?, unit(sub(c, b))?), face.normal) < -SAME {
                return None;
            }
        }
        loops.push(corners);
    }
    // For each corner of each face, how far it moves per unit of offset.
    let mut moves: Vec<Vec<[f64; 3]>> = Vec::new();
    for (f, (corners, face)) in loops.iter().zip(&faces).enumerate() {
        let n = corners.len();
        let mut row = Vec::new();
        for i in 0..n {
            let v = at(corners, i, 0)?;
            let (before, after) = (at(corners, i, n - 1)?, at(corners, i, 1)?);
            let back = neighbour(&loops, f, before, v)?;
            let ahead = neighbour(&loops, f, v, after)?;
            let others = loops
                .iter()
                .enumerate()
                .filter(|(g, c)| *g != f && c.contains(&v))
                .count();
            let step = match (back, ahead) {
                (None, None) if others == 0 => face.normal,
                (Some(g), None) | (None, Some(g)) if others == 1 => {
                    let (crease_end, rim_end) = if back.is_some() {
                        (before, after)
                    } else {
                        (after, before)
                    };
                    let other = faces.get(g)?.normal;
                    let cosine = dot(face.normal, other);
                    if cosine < -0.9 {
                        return None;
                    }
                    let [x, y, z] = face.normal;
                    let [u, w, t] = other;
                    let square = along([0.0; 3], [x + u, y + w, z + t], 1.0 / (1.0 + cosine));
                    let crease = unit(sub(point(crease_end)?, point(v)?))?;
                    // The normal of the rim wall's plane.
                    let wall = cross(unit(sub(point(rim_end)?, point(v)?))?, face.normal);
                    let lean = dot(crease, wall);
                    if lean.abs() <= SAME {
                        return None;
                    }
                    along(square, crease, -dot(square, wall) / lean)
                }
                _ => return None,
            };
            row.push(step);
        }
        moves.push(row);
    }
    // Where face `g` puts its copy of point `v`.
    let step_of = |g: usize, v: usize| -> Option<[f64; 3]> {
        let i = loops.get(g)?.iter().position(|c| *c == v)?;
        moves.get(g)?.get(i).copied()
    };
    // At a crease's end the two faces' points agree, or a triangle joins them: where they are
    // within `SAME` both take the first face's.
    let reach = low.abs().max(high.abs());
    let mut shared = moves.clone();
    let mut stepped: Vec<(usize, usize, usize)> = Vec::new();
    for (f, corners) in loops.iter().enumerate() {
        for (i, &v) in corners.iter().enumerate() {
            for g in f + 1..loops.len() {
                let (Some(mine), Some(theirs)) = (step_of(f, v), step_of(g, v)) else {
                    continue;
                };
                if length(sub(mine, theirs)) * reach > SAME {
                    stepped.push((v, f, g));
                } else {
                    let j = loops.get(g)?.iter().position(|c| *c == v)?;
                    let first = *shared.get(f)?.get(i)?;
                    *shared.get_mut(g)?.get_mut(j)? = first;
                }
            }
        }
    }
    let moved = |g: usize, v: usize, offset: f64| -> Option<[f64; 3]> {
        let i = loops.get(g)?.iter().position(|c| *c == v)?;
        Some(along(point(v)?, *shared.get(g)?.get(i)?, offset))
    };
    let mut made = Vec::new();
    // The two skins.
    for offset in [low, high] {
        for (f, corners) in loops.iter().enumerate() {
            let mut skin = Vec::new();
            for i in 0..corners.len() {
                let (a, b) = (at(corners, i, 0)?, at(corners, i, 1)?);
                let (from, to) = (moved(f, a, offset)?, moved(f, b, offset)?);
                let way = unit(sub(point(b)?, point(a)?))?;
                if dot(sub(to, from), way) <= SAME {
                    return None;
                }
                skin.push(from);
                if let Some(g) = neighbour(&loops, f, a, b)? {
                    // The neighbour's corners that fall inside this face's edge along the mitre.
                    let (p, q) = (moved(g, a, offset)?, moved(g, b, offset)?);
                    let start = point(a)?;
                    let place = |x: [f64; 3]| dot(sub(x, start), way);
                    let (t0, t1, s0, s1) = (place(from), place(to), place(p), place(q));
                    if t1.min(s1) - t0.max(s0) <= SAME {
                        return None;
                    }
                    if s0 - t0 > SAME {
                        skin.push(p);
                    }
                    if t1 - s1 > SAME {
                        skin.push(q);
                    }
                }
            }
            made.push(skin);
        }
    }
    // The rim walls.
    for (f, corners) in loops.iter().enumerate() {
        for i in 0..corners.len() {
            let (a, b) = (at(corners, i, 0)?, at(corners, i, 1)?);
            if neighbour(&loops, f, a, b)?.is_some() {
                continue;
            }
            // Each way, a wall passes through the sheet's own corner where a triangle stops.
            let through = |v: usize| symmetric && stepped.iter().any(|s| s.0 == v);
            let mut wall = vec![moved(f, a, low)?, moved(f, b, low)?];
            if through(b) {
                wall.push(point(b)?);
            }
            wall.push(moved(f, b, high)?);
            wall.push(moved(f, a, high)?);
            if through(a) {
                wall.push(point(a)?);
            }
            made.push(wall);
        }
    }
    for &(v, f, g) in &stepped {
        for offset in [low, high] {
            if offset.abs() > SAME {
                made.push(vec![point(v)?, moved(f, v, offset)?, moved(g, v, offset)?]);
            }
        }
    }
    // Faces that share no corner stay clear of each other.
    let mut boxes = Vec::new();
    for (f, corners) in loops.iter().enumerate() {
        let mut least = [f64::INFINITY; 3];
        let mut most = [f64::NEG_INFINITY; 3];
        for &v in corners {
            for offset in [low, high] {
                let p = moved(f, v, offset)?;
                for ((lo, hi), x) in least.iter_mut().zip(&mut most).zip(p) {
                    *lo = lo.min(x);
                    *hi = hi.max(x);
                }
            }
        }
        boxes.push((least, most));
    }
    for (f, (a, one)) in loops.iter().zip(&boxes).enumerate() {
        for (b, two) in loops.iter().zip(&boxes).skip(f + 1) {
            let apart = one
                .0
                .iter()
                .zip(&two.1)
                .chain(two.0.iter().zip(&one.1))
                .any(|(lo, hi)| *lo > *hi + SAME);
            if !apart && !a.iter().any(|v| b.contains(v)) {
                return None;
            }
        }
    }
    Some(made)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two walls of a tapered loft, (0,0)-(40,0)-(40,30) at z = 0 to (0,0)-(56,0)-(56,42) at
    /// z = 20: the y = 0 wall and the wall x = 40 + 0.8 z, both turned outward. Their crease
    /// leans 16 in 20, so at each end a triangle joins the two rim walls. The volume is the
    /// thickness times the two skins' areas half way out: 960 and 36 L, L = sqrt(656), each
    /// longer by o L at offset o, so 0.6 (960 + 36 L + 0.6 L) outward, 0.6 less inward.
    #[test]
    fn a_leaning_crease_is_closed_with_a_triangle_at_each_end() {
        let points = [
            [0.0, 0.0, 0.0],
            [40.0, 0.0, 0.0],
            [56.0, 0.0, 20.0],
            [0.0, 0.0, 20.0],
            [40.0, 30.0, 0.0],
            [56.0, 42.0, 20.0],
        ];
        let k = crate::det::sqrt(1.64);
        let faces = [
            SheetFace {
                corners: vec![0, 1, 2, 3],
                normal: [0.0, -1.0, 0.0],
            },
            SheetFace {
                corners: vec![1, 4, 5, 2],
                normal: [1.0 / k, 0.0, -0.8 / k],
            },
        ];
        let l = crate::det::sqrt(656.0);
        for (thickness, symmetric, volume) in [
            (0.6, false, 0.6 * (960.0 + 36.6 * l)),
            (-0.6, false, 0.6 * (960.0 + 35.4 * l)),
            (0.6, true, 0.6 * (960.0 + 36.0 * l)),
        ] {
            let made = thickened_sheet(&points, &faces, thickness, symmetric).unwrap_or_default();
            // Two skins of two faces, six rim walls, a triangle at each end of the crease on
            // each side that moves.
            assert_eq!(made.len(), if symmetric { 14 } else { 12 });
            // Every edge of the polygons is used twice, so they close.
            let edges: Vec<([f64; 3], [f64; 3])> = made
                .iter()
                .flat_map(|p| {
                    p.iter()
                        .zip(p.iter().cycle().skip(1))
                        .map(|(a, b)| (*a, *b))
                })
                .collect();
            for (a, b) in &edges {
                let uses = edges
                    .iter()
                    .filter(|(c, d)| (c, d) == (a, b) || (d, c) == (a, b))
                    .count();
                assert_eq!(uses, 2, "{a:?} {b:?}");
            }
            assert!(
                (enclosed(&made) - volume).abs() < 1e-6,
                "{} against {volume}",
                enclosed(&made)
            );
        }
    }

    /// The volume the closed polygons hold, each first turned to run its shared edges against
    /// its neighbours.
    fn enclosed(polygons: &[Vec<[f64; 3]>]) -> f64 {
        let mut turned: Vec<Option<Vec<[f64; 3]>>> = vec![None; polygons.len()];
        if let (Some(slot), Some(p)) = (turned.first_mut(), polygons.first()) {
            *slot = Some(p.clone());
        }
        for _ in 0..polygons.len() {
            for (i, p) in polygons.iter().enumerate() {
                if turned.get(i).is_some_and(Option::is_some) {
                    continue;
                }
                let sides = |q: &[[f64; 3]]| {
                    q.iter()
                        .zip(q.iter().cycle().skip(1))
                        .map(|(a, b)| (*a, *b))
                        .collect::<Vec<_>>()
                };
                let done: Vec<_> = turned.iter().flatten().flat_map(|q| sides(q)).collect();
                let mine = sides(p);
                let against = mine.iter().any(|(a, b)| done.contains(&(*b, *a)));
                let with = mine.iter().any(|(a, b)| done.contains(&(*a, *b)));
                if let Some(slot) = turned.get_mut(i) {
                    if against {
                        *slot = Some(p.clone());
                    } else if with {
                        *slot = Some(p.iter().rev().copied().collect());
                    }
                }
            }
        }
        let six: f64 = turned
            .iter()
            .flatten()
            .filter_map(|p| p.split_first())
            .map(|(first, rest)| {
                rest.iter()
                    .zip(rest.iter().skip(1))
                    .map(|(a, b)| dot(*first, cross(*a, *b)))
                    .sum::<f64>()
            })
            .sum();
        six.abs() / 6.0
    }
}
