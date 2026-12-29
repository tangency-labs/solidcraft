//! The wall of a flat-faced sheet, as flat polygons: what thickening a sheet of flat faces
//! creased along straight edges makes, worked out exactly.
//!
//! Each face moves along its normal, and two faces meeting at a crease stay mitred on the line
//! where their offset planes meet. A face's rim is walled in the plane square to the face through
//! that edge. Where a crease leans against the rims, the two faces' rim walls reach the mitre
//! line at different points: the wall is closed there by the flat triangle between the crease's
//! end and the two points (tangency-labs/solidcraft#38581).

use cad_values::Vec3;

use crate::bezier::SpaceBezier;
use crate::path::PathSpan;
use crate::vec_geom::Vec3Geom;

/// One flat face of a sheet.
pub struct SheetFace {
    /// Its corners, as indices into the sheet's points, in the order its one loop passes them.
    pub corners: Vec<usize>,
    /// Its normal, of any length: the side a positive thickness grows to.
    pub normal: [f64; 3],
}

/// What a polygon of the thickened wall comes from in the sheet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WallFrom {
    /// A copy of face `face`: the one at the thickness (`far`), or the one on the sheet itself
    /// (half the thickness behind it where the wall is symmetric).
    Skin {
        /// The face, as an index into the sheet's faces.
        face: usize,
        /// Whether it is the copy along the normal, or at the whole thickness.
        far: bool,
    },
    /// The wall across face `face`'s rim edge between the points `ends`.
    Rim {
        /// The face, as an index into the sheet's faces.
        face: usize,
        /// The edge's ends, as indices into the sheet's points.
        ends: [usize; 2],
    },
    /// A triangle closing a crease's end, on no one face or edge of the sheet.
    Closing,
}

/// One flat polygon of the thickened wall.
#[derive(Clone, Debug, PartialEq)]
pub struct SheetWall {
    /// Its corners in order.
    pub corners: Vec<[f64; 3]>,
    /// What it comes from.
    pub from: WallFrom,
}

/// Whether the segments `a` and `b` have the same ends, either way round.
#[must_use]
pub fn same_ends([a, b]: [[f64; 3]; 2], [c, d]: [[f64; 3]; 2]) -> bool {
    let at = |p, q| length(sub(p, q)) <= SAME;
    at(a, c) && at(b, d) || at(a, d) && at(b, c)
}

/// Whether the curve `spans` runs along the segment between `ends`, so that a face's edge on it
/// is a side of a polygon: every control point of every span lies on the segment, within the
/// distance at which two points are one, and a span of positive weights stays in the hull of its
/// control points. Where the curve goes decides it, not its kind: a loft's straight edges are
/// B-splines of degree 1 through two sections and of a higher degree through more. `false` for no
/// spans and for one that does not evaluate.
#[must_use]
pub fn runs_along_segment(spans: &[PathSpan], ends: [[f64; 3]; 2]) -> bool {
    let [a, b] = ends.map(Vec3::from);
    let on = |span: &PathSpan| {
        crate::space_section::span_beziers(span).is_some_and(|pieces| {
            pieces
                .iter()
                .flat_map(SpaceBezier::ctrl)
                .all(|q| q.project().is_some_and(|p| p.dist_to_segment(a, b) <= SAME))
        })
    };
    !spans.is_empty() && spans.iter().all(on)
}

/// The corner of a sheet's wall over a straight fold, between the ends of the two walls beside it
/// and the planes they run on along from there: a prism along the fold.
#[derive(Clone, Debug, PartialEq)]
pub struct FoldCorner {
    /// The axes of the plane square to the fold that `corners` are in, from a point of the fold.
    /// Their cross product is the direction the first face's walk passes the fold in.
    pub x: [f64; 3],
    /// See `x`.
    pub y: [f64; 3],
    /// The fold itself, the end of one wall's far side, the line where the two far sides meet when
    /// they run on straight, and the end of the other's; counter-clockwise. So the second and
    /// third sides of the outline are the corner's outer faces.
    pub corners: [[f64; 2]; 4],
}

/// The corner over the fold between two faces with the unit `normals`, each the same all along the
/// fold, where the wall grows by `thickness` (negative: against the normals). `along` is the unit
/// direction in which the first face's walk, counter-clockwise about its normal, passes the fold.
/// With unit normals at an angle `a`, the two far sides meet at `thickness * tan(a / 2)` from
/// where each wall ends. `None` where the fold closes on that side, where it is flat, and where
/// the faces fold back on each other so sharply that the corner would reach out more than about
/// four times the thickness (as [`thickened_sheet`] has it).
#[must_use]
pub fn fold_corner(along: [f64; 3], normals: [[f64; 3]; 2], thickness: f64) -> Option<FoldCorner> {
    let [x, other] = normals;
    let y = cross(along, x);
    let (cosine, sine) = (dot(other, x), dot(other, y));
    // The first face runs from the fold against `y`, so the fold opens on the normals' side where
    // the second normal leans along `y`.
    let opens = sine * thickness > SAME * thickness.abs();
    if !opens || cosine < -0.9 {
        return None;
    }
    let first = [thickness, 0.0];
    let second = [thickness * cosine, thickness * sine];
    let tip = [thickness, thickness * sine / (1.0 + cosine)];
    let corners = if thickness > 0.0 {
        [[0.0; 2], first, tip, second]
    } else {
        [[0.0; 2], second, tip, first]
    };
    Some(FoldCorner { x, y, corners })
}

/// What lies across an edge of a face.
#[derive(Clone, Copy)]
enum Across {
    /// The one other face, running the edge the other way.
    Face(usize),
    /// Nothing: a rim edge.
    Rim,
    /// An edge of three faces, or of two that disagree.
    Unproven,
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

/// The unit vector along `a`, of any finite length but zero: scaled by its largest part first,
/// so that squaring neither overflows nor vanishes.
fn direction(a: [f64; 3]) -> Option<[f64; 3]> {
    if !a.iter().all(|x| x.is_finite()) {
        return None;
    }
    let most = a.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
    if most == 0.0 {
        return None;
    }
    let scaled = a.map(|x| x / most);
    Some(along([0.0; 3], scaled, 1.0 / length(scaled)))
}

/// The corner `step` places on from place `i` of a loop.
fn at(corners: &[usize], i: usize, step: usize) -> Option<usize> {
    corners.get((i + step) % corners.len().max(1)).copied()
}

/// What lies across the edge of face `face` from the point `a` to the point `b` (faces turned to
/// one side run a shared edge opposite ways).
fn neighbour(loops: &[Vec<usize>], face: usize, a: usize, b: usize) -> Across {
    let mut found = Across::Rim;
    for (g, corners) in loops.iter().enumerate() {
        if g == face {
            continue;
        }
        for (i, &from) in corners.iter().enumerate() {
            let to = at(corners, i, 1);
            if from == b && to == Some(a) {
                if matches!(found, Across::Face(_)) {
                    return Across::Unproven;
                }
                found = Across::Face(g);
            } else if from == a && to == Some(b) {
                return Across::Unproven;
            }
        }
    }
    found
}

/// The faces of the solid that thickening the sheet `faces` by `thickness` makes (negative:
/// against the normals), or half of it each way when `symmetric`: flat polygons that close up,
/// each with its corners in order (their winding is for the sewing to settle) and what it comes
/// from.
///
/// `None` for a sheet this does not prove: a face that is not convex, an edge of three faces, a
/// corner of three faces, faces turned to opposite sides, a crease folded nearly back on itself
/// or running along a rim, a thickness that turns an edge round or uses up a crease, a thickness
/// too small for a closing triangle the crease needs, or two faces that share no edge whose walls
/// no plane along an axis or along either face parts.
#[must_use]
pub fn thickened_sheet(
    points: &[[f64; 3]],
    faces: &[SheetFace],
    thickness: f64,
    symmetric: bool,
) -> Option<Vec<SheetWall>> {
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
                normal: direction(face.normal)?,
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
            let back = neighbour(&loops, f, before, v);
            let ahead = neighbour(&loops, f, v, after);
            let others = loops
                .iter()
                .enumerate()
                .filter(|(g, c)| *g != f && c.contains(&v))
                .count();
            let step = match (back, ahead) {
                (Across::Rim, Across::Rim) if others == 0 => face.normal,
                (Across::Face(g), Across::Rim) | (Across::Rim, Across::Face(g)) if others == 1 => {
                    let (crease_end, rim_end) = if matches!(back, Across::Face(_)) {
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
    for (far, offset) in [(false, low), (true, high)] {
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
                let across = match neighbour(&loops, f, a, b) {
                    Across::Face(g) => Some(g),
                    Across::Rim => None,
                    Across::Unproven => return None,
                };
                if let Some(g) = across {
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
            made.push(SheetWall {
                corners: skin,
                from: WallFrom::Skin { face: f, far },
            });
        }
    }
    // The rim walls.
    for (f, corners) in loops.iter().enumerate() {
        for i in 0..corners.len() {
            let (a, b) = (at(corners, i, 0)?, at(corners, i, 1)?);
            match neighbour(&loops, f, a, b) {
                Across::Rim => {}
                Across::Face(_) => continue,
                Across::Unproven => return None,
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
            made.push(SheetWall {
                corners: wall,
                from: WallFrom::Rim {
                    face: f,
                    ends: [a, b],
                },
            });
        }
    }
    for &(v, f, g) in &stepped {
        for offset in [low, high] {
            if offset.abs() > SAME {
                made.push(SheetWall {
                    corners: vec![point(v)?, moved(f, v, offset)?, moved(g, v, offset)?],
                    from: WallFrom::Closing,
                });
            } else if offset != 0.0 {
                // The crease needs this triangle: without it the walls stay open.
                return None;
            }
        }
    }
    // Faces that share no corner stay clear of each other: the wall on a face lies in the hull of
    // its corners moved to each skin, so a direction in which two hulls' reaches do not meet
    // parts them. The opposite walls of a leaning tube overlap in their boxes, but each lies
    // wholly to one side of the other's plane.
    let mut hulls = Vec::new();
    for (f, corners) in loops.iter().enumerate() {
        let mut hull = Vec::new();
        for &v in corners {
            for offset in [low, high] {
                hull.push(moved(f, v, offset)?);
            }
        }
        hulls.push(hull);
    }
    for (f, ((a, one), mine)) in loops.iter().zip(&hulls).zip(&faces).enumerate() {
        for ((b, two), theirs) in loops.iter().zip(&hulls).zip(&faces).skip(f + 1) {
            if a.iter().any(|v| b.contains(v)) {
                continue;
            }
            let parted = |direction: [f64; 3]| {
                let reach = |hull: &[[f64; 3]]| crate::vector::reach_along(hull, direction);
                reach(one)
                    .zip(reach(two))
                    .is_some_and(|(x, y)| x.near > y.far + SAME || y.near > x.far + SAME)
            };
            let axes = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
            if !axes
                .into_iter()
                .chain([mine.normal, theirs.normal])
                .any(parted)
            {
                return None;
            }
        }
    }
    Some(made)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fold along z between a face that comes in along x (it runs from the fold towards -x) and
    /// one that turns down by the angle whose half has the tangent 1/2: cosine 3/5, sine 4/5. Its
    /// walk about the normal +y passes the fold along -z. Over the top the corner of a wall of 2
    /// reaches 2 · 1/2 = 1 on from where each wall ends, and its area is 2 · 2 / 2 on either side of
    /// the line to the tip, so 2. Below, the fold closes; seen with both normals turned, the walk
    /// passes the other way, and it is the wall against the normals that opens.
    #[test]
    fn a_fold_is_closed_where_its_walls_run_on_straight() {
        let normals = [[0.0, 1.0, 0.0], [0.8, 0.6, 0.0]];
        let turned = normals.map(|n| n.map(|c| -c));
        let area = |c: &[[f64; 2]; 4]| -> f64 {
            let next = c.iter().cycle().skip(1);
            0.5 * c
                .iter()
                .zip(next)
                .map(|([x, y], [u, v])| x * v - u * y)
                .sum::<f64>()
        };
        for (along, normals, thickness) in [
            ([0.0, 0.0, -1.0], normals, 2.0),
            ([0.0, 0.0, 1.0], turned, -2.0),
        ] {
            let made = fold_corner(along, normals, thickness).expect("opens");
            assert!((area(&made.corners) - 2.0).abs() < 1e-12, "{made:?}");
            let [_, _, [tx, ty], _] = made.corners;
            let tip = along_two(made.x, tx, made.y, ty);
            assert!(length(sub(tip, [1.0, 2.0, 0.0])) < 1e-12, "{tip:?}");
            assert_eq!(fold_corner(along, normals, -thickness), None);
        }
        // Flat, and folded back so that the normals are 165 degrees apart.
        let [first, _] = normals;
        assert_eq!(fold_corner([0.0, 0.0, -1.0], [first, first], 2.0), None);
        let back = [crate::det::sin(2.88), crate::det::cos(2.88), 0.0];
        assert_eq!(fold_corner([0.0, 0.0, -1.0], [first, back], 2.0), None);
    }

    fn along_two(x: [f64; 3], s: f64, y: [f64; 3], t: f64) -> [f64; 3] {
        along(along([0.0; 3], x, s), y, t)
    }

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
            let count = |from: fn(&WallFrom) -> bool| made.iter().filter(|w| from(&w.from)).count();
            assert_eq!(count(|f| matches!(f, WallFrom::Skin { .. })), 4);
            assert_eq!(count(|f| matches!(f, WallFrom::Rim { .. })), 6);
            let made: Vec<Vec<[f64; 3]>> = made.into_iter().map(|w| w.corners).collect();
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

    /// A straight edge is one whose control points lie on the segment between its ends, whatever
    /// its kind or degree: a line, and a quadratic whose middle point is anywhere along it. A
    /// quadratic whose middle point is 0.002 off the segment bows 0.001 off it, and one whose
    /// middle point is past the end runs past the end.
    #[test]
    fn an_edge_is_straight_where_its_control_points_lie_on_its_segment() {
        use crate::bezier::HPoint;

        let (a, b) = (Vec3::new(40.0, 0.0, 0.0), Vec3::new(56.0, 0.0, 20.0));
        let through = |points: &[Vec3]| {
            let ctrl: Vec<HPoint> = points.iter().map(|p| HPoint::weighted(*p, 1.0)).collect();
            PathSpan::Bezier(SpaceBezier::new(&ctrl).unwrap())
        };
        let runs = |spans: &[PathSpan]| runs_along_segment(spans, [a, b].map(|p| [p.x, p.y, p.z]));
        let middle = Vec3::new(48.0, 0.0, 10.0);
        let early = Vec3::new(44.0, 0.0, 5.0);
        assert!(runs(&[PathSpan::Line { a, b }]));
        assert!(runs(&[through(&[a, b])]));
        assert!(runs(&[through(&[b, a])]));
        assert!(runs(&[through(&[a, early, b])]));
        assert!(runs(&[through(&[a, early, middle]), through(&[middle, b])]));
        assert!(!runs(&[through(&[a, Vec3::new(48.0, 0.002, 10.0), b])]));
        assert!(!runs(&[through(&[a, Vec3::new(64.0, 0.0, 30.0), b])]));
        assert!(!runs(&[]));
    }

    /// A tube leaning over so far that its opposite walls overlap in their boxes: the square
    /// (0,0)-(10,10) at z = 0 to the square (30,0)-(40,10) at z = 10. The walls x = 3 z and
    /// x = 10 + 3 z are 10 / √10 apart, and each skin lies to one side of the other wall. All
    /// four walls grow out: y = 0 and y = 10 are parallelograms of 100, the leaning two 10 L,
    /// L = √1000. Each pair of neighbours is square to each other (one normal is along y, the
    /// other has no part along it), so at offset o each wall grows by o L at both its creases:
    /// 0.5 (200 + 20 L + 8 L 0.25) = 100 + 11 L.
    #[test]
    fn the_opposite_walls_of_a_leaning_tube_stay_clear() {
        let square = |x: f64, z: f64| {
            [
                [x, 0.0, z],
                [x + 10.0, 0.0, z],
                [x + 10.0, 10.0, z],
                [x, 10.0, z],
            ]
        };
        let points: Vec<[f64; 3]> = square(0.0, 0.0)
            .into_iter()
            .chain(square(30.0, 10.0))
            .collect();
        let wall = |corners: [usize; 4], normal: [f64; 3]| SheetFace {
            corners: corners.to_vec(),
            normal,
        };
        let faces = [
            wall([0, 1, 5, 4], [0.0, -1.0, 0.0]),
            wall([1, 2, 6, 5], [1.0, 0.0, -3.0]),
            wall([2, 3, 7, 6], [0.0, 1.0, 0.0]),
            wall([3, 0, 4, 7], [-1.0, 0.0, 3.0]),
        ];
        let made: Vec<Vec<[f64; 3]>> = thickened_sheet(&points, &faces, 0.5, false)
            .unwrap_or_default()
            .into_iter()
            .map(|w| w.corners)
            .collect();
        let volume = 100.0 + 11.0 * crate::det::sqrt(1000.0);
        assert!(
            (enclosed(&made) - volume).abs() < 1e-6,
            "{} against {volume}",
            enclosed(&made)
        );
    }

    /// A face's normal only says which way: one whose square overflows or is far below the
    /// positional tolerance thickens a 2 x 2 square by 0.5 into 2 mm³ as a unit one does.
    #[test]
    fn a_normal_of_any_length_gives_the_same_wall() {
        let points = [
            [0.0, 0.0, 0.0],
            [2.0, 0.0, 0.0],
            [2.0, 2.0, 0.0],
            [0.0, 2.0, 0.0],
        ];
        let square = |z: f64| {
            let face = SheetFace {
                corners: vec![0, 1, 2, 3],
                normal: [0.0, 0.0, z],
            };
            thickened_sheet(&points, &[face], 0.5, false)
        };
        for z in [1.0, 1e200, 1e-7, 1e-200] {
            let made: Vec<Vec<[f64; 3]>> = square(z)
                .unwrap_or_default()
                .into_iter()
                .map(|w| w.corners)
                .collect();
            assert!((enclosed(&made) - 2.0).abs() < 1e-9, "{z}");
        }
        for z in [0.0, f64::NAN, f64::INFINITY] {
            assert!(square(z).is_none(), "{z}");
        }
    }

    /// A crease leaning 2 along x for each 1 up, between the walls y = 0 and x = 40 + 2 z: the
    /// two walls' points at its end are (√5, -1, 0) and (1/√5, -1, -2/√5) per unit of offset, 2
    /// apart. At 1.5e-6 symmetric each side moves 0.75e-6, so they are 1.5e-6 apart and need a
    /// closing triangle that is too small to make: nothing is better than walls left open.
    #[test]
    fn a_closing_triangle_too_small_to_make_refuses_the_wall() {
        let points = [
            [0.0, 0.0, 0.0],
            [40.0, 0.0, 0.0],
            [80.0, 0.0, 20.0],
            [0.0, 0.0, 20.0],
            [40.0, 30.0, 0.0],
            [80.0, 42.0, 20.0],
        ];
        let faces = [
            SheetFace {
                corners: vec![0, 1, 2, 3],
                normal: [0.0, -1.0, 0.0],
            },
            SheetFace {
                corners: vec![1, 4, 5, 2],
                normal: [1.0, 0.0, -2.0],
            },
        ];
        assert!(thickened_sheet(&points, &faces, 1.5e-6, true).is_none());
        assert!(thickened_sheet(&points, &faces, 0.5, true).is_some());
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
