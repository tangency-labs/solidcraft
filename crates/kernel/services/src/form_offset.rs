//! Where Thicken puts the copied skin of a Form's sheet, so that the wall is as thick as asked on
//! the limit surface and not only between the controls (main's #40710). scx-forms has only the
//! older offset of the controls themselves (`cage::offset_controls`), so main's maths
//! (`solidcore_forms::form_cage::{offset_aims, bound_aims, offset_limit}`) is here, unchanged, on
//! scx's vectors.

use std::collections::BTreeMap;

use scx_forms::cage::{MAX_FACES, MAX_POINTS};
use scx_forms::subdivision::{MAX_STEP_FACES, MAX_STEP_POINTS};
use scx_num::vector3d::Vec3;

/// Why a sheet of controls can't be offset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OffsetRefused(pub &'static str);

impl std::fmt::Display for OffsetRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for OffsetRefused {}

type Result<T> = std::result::Result<T, OffsetRefused>;

fn bad(reason: &'static str) -> OffsetRefused {
    OffsetRefused(reason)
}

fn finite(v: Vec3) -> bool {
    v.to_array().into_iter().all(f64::is_finite)
}

fn unit(v: Vec3) -> Option<Vec3> {
    let length = v.length();
    (length.is_finite() && length > 1e-9).then(|| v / length)
}

/// The normal at each control, as long as twice the area of the faces around it: the sum of their
/// vector areas ([`face_areas`]). Zero for a control no face uses.
fn control_normals(points: &[Vec3], faces: &[Vec<usize>]) -> Result<Vec<Vec3>> {
    if points.len() > MAX_POINTS || faces.len() > MAX_FACES {
        return Err(bad("control normal budget exceeded"));
    }
    let mut normals = vec![Vec3::ZERO; points.len()];
    for (face, area) in faces.iter().zip(face_areas(points, faces)?) {
        for &index in face {
            *normals.get_mut(index).ok_or_else(|| bad("invalid normal control"))? += area;
        }
    }
    Ok(normals)
}

/// Each face's vector area, twice over: taken about the face's first corner so that it keeps its
/// digits far from the origin. Within the budget of a cage subdivided for evaluation.
fn face_areas(points: &[Vec3], faces: &[Vec<usize>]) -> Result<Vec<Vec3>> {
    if points.len() > MAX_STEP_POINTS || faces.len() > MAX_STEP_FACES {
        return Err(bad("control normal budget exceeded"));
    }
    let point = |index: usize| points.get(index).copied().filter(|&p| finite(p)).ok_or_else(|| bad("invalid normal control"));
    faces
        .iter()
        .map(|face| {
            let &[first, second, _, ..] = face.as_slice() else {
                return Err(bad("control normals need at least three corners"));
            };
            let origin = point(first)?;
            let mut last = point(second)? - origin;
            let mut normal = Vec3::ZERO;
            for &index in face.iter().skip(2) {
                let next = point(index)? - origin;
                normal += last.cross(next);
                last = next;
            }
            Ok(normal)
        })
        .collect()
}

/// Where Thicken aims the limit point of each of the first `count` points of `points`: `points`
/// are the limit points of a cage subdivided a few times and its first `count` points the
/// controls of the cage before (a control keeps its index under subdivision). The aim is
/// `distance` along the unit sum of the vector areas of the faces round the point; with every
/// level those faces shrink onto the limit point, so this tends to the surface's normal there.
///
/// Where the fully sharp edges `sharp` part the faces round a point into exactly two sides (a
/// point on a sharp crease, or where one meets the rim), the aim is the mitre of the two sides
/// instead, so that the copy lies `distance` off both and a flat side stays flat:
/// (n1 + n2) × distance / (1 + n1 · n2), n1 and n2 the unit normals of the sides, each the unit
/// sum of its faces' vector areas. It is at most twice the distance long, which it reaches
/// where the sides fold by 120°; a sharper fold keeps that length. A point where three or more
/// sides meet takes the plain aim.
///
/// # Errors
/// [`OffsetRefused`] for a distance that is not finite, more controls than points or
/// than an editable cage has, a cage past the evaluation budget, a face with fewer than three
/// corners or a corner that is not a finite point, and a point whose faces have no normal.
pub fn offset_aims(points: &[Vec3], faces: &[Vec<usize>], sharp: &[[usize; 2]], count: usize, distance: f64) -> Result<Vec<Vec3>> {
    if !distance.is_finite() || count > points.len() || count > MAX_POINTS {
        return Err(bad("offset aims need a finite distance and the controls among the points"));
    }
    let areas = face_areas(points, faces)?;
    // A sum of vector areas gives a direction once it is longer than the 1e-9 [`unit`] takes,
    // scaled down with the faces where the largest is smaller than 1: so a sheet of small faces,
    // subdivided, keeps its normals and mitres.
    let least = 1e-9 * areas.iter().map(|a| a.length()).fold(0.0, f64::max).min(1.0);
    let direction = |v: Vec3| {
        let length = v.length();
        (length.is_finite() && length > least).then(|| v / length)
    };
    let mut around = vec![Vec::new(); count];
    for (f, face) in faces.iter().enumerate() {
        for &v in face {
            if let Some(list) = around.get_mut(v) {
                list.push(f);
            }
        }
    }
    let sharp: std::collections::BTreeSet<(usize, usize)> = sharp.iter().map(|&[a, b]| (a.min(b), a.max(b))).collect();
    let sum = |faces: &mut dyn Iterator<Item = &usize>| faces.fold(Vec3::ZERO, |total, &f| total + areas.get(f).copied().unwrap_or(Vec3::ZERO));
    around
        .iter()
        .enumerate()
        .map(|(v, round)| {
            let plain = direction(sum(&mut round.iter())).map(|n| n * distance).ok_or_else(|| bad("undefined limit normal"));
            let Some([one, other]) = two_sides(faces, round, v, &sharp) else {
                return plain;
            };
            let (Some(n1), Some(n2)) = (direction(sum(&mut one.iter())), direction(sum(&mut other.iter()))) else {
                return plain;
            };
            let bend = 1.0 + n1.dot(n2);
            if bend >= 0.5 {
                return Ok((n1 + n2) * (distance / bend));
            }
            match unit(n1 + n2) {
                Some(along) => Ok(along * (2.0 * distance)),
                None => plain,
            }
        })
        .collect()
}

/// Least cosine between an aim and the aim taken on the cage that [`bound_aims`] keeps the aim
/// at: past 37° the limit surface folds near the point, as beside a rim corner dragged far in,
/// and its normal there points anywhere. In a model of 98 sheets without creases the copy then
/// lands farther off the thickness than moving the controls along their cage normals on 3 (at
/// 60°: on 8).
const LEAN: f64 = 0.8;

/// Most a mitre may step along an edge from its point, as a share of the edge, in
/// [`bound_aims`]: past about 0.8 the copy folds over itself on the inside of a sharp fold.
const REACH: f64 = 0.75;

/// [`offset_aims`] of a sheet's controls `points` (its faces `faces`, its fully sharp edges
/// `sharp`) kept within what the cage allows. An aim that leans by more than [`LEAN`] allows
/// both off the same aim taken on the cage itself ([`offset_aims`] of `points`: the cage normal
/// times `distance`, or on a crease the mitre of the cage's two sides) and off the cage normal
/// is replaced by the aim on the cage, as Thicken moved every point along its cage normal
/// before it aimed at the limit surface. Then at a point on a crease (a fully sharp edge
/// between two faces) a mitre longer than `distance` is shortened so that it steps at most
/// [`REACH`] of each other edge from the point along it, but never below `distance`: so on the
/// inside of a fold whose faces are narrow, the copy is thinner instead of folding over.
///
/// # Errors
/// [`OffsetRefused`]: a distance that is not finite, an aim count other than the
/// points', more points or faces than an editable cage has, a face of fewer than three corners
/// or naming a point the sheet does not have, a corner that is not a finite point, and a point
/// whose aim on the cage is the plain one but whose faces have no normal.
pub fn bound_aims(points: &[Vec3], faces: &[Vec<usize>], sharp: &[[usize; 2]], aims: &[Vec3], distance: f64) -> Result<Vec<Vec3>> {
    if !distance.is_finite() || aims.len() != points.len() {
        return Err(bad("bounded aims need a finite distance and one aim a point"));
    }
    let on_cage = offset_aims(points, faces, sharp, points.len(), distance)?;
    let normals = control_normals(points, faces)?;
    // Each edge with the number of faces on it.
    let mut edges: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    for face in faces {
        for (&a, &b) in face.iter().zip(face.iter().cycle().skip(1)) {
            *edges.entry((a.min(b), a.max(b))).or_default() += 1;
        }
    }
    let creases: std::collections::BTreeSet<(usize, usize)> =
        sharp.iter().map(|&[a, b]| (a.min(b), a.max(b))).filter(|edge| edges.get(edge) == Some(&2)).collect();
    let mut around = vec![Vec::new(); points.len()];
    for &(a, b) in edges.keys() {
        around.get_mut(a).ok_or_else(|| bad("invalid normal control"))?.push(b);
        around.get_mut(b).ok_or_else(|| bad("invalid normal control"))?.push(a);
    }
    let crease = |v: usize, w: usize| creases.contains(&(v.min(w), v.max(w)));
    Ok(points
        .iter()
        .zip(aims)
        .zip(&around)
        .zip(normals.into_iter().zip(on_cage))
        .enumerate()
        .map(|(v, (((&p, &aim), near), (normal, cage)))| {
            let along = |toward: Vec3| toward.length() > 0.0 && aim.dot(toward) >= LEAN * aim.length() * toward.length();
            let aim = if along(cage) || along(normal * distance.signum()) { aim } else { cage };
            let length = aim.length();
            if near.iter().any(|&w| crease(v, w)) {
                let shorter = near.iter().filter(|&&w| !crease(v, w)).filter_map(|&w| points.get(w)).fold(1.0_f64, |k, &q| {
                    let edge = q - p;
                    let step = aim.dot(edge) / edge.length();
                    if step > 0.0 { k.min(REACH * edge.length() / step) } else { k }
                });
                if shorter < 1.0 && length > distance.abs() {
                    return aim * (distance.abs().max(shorter * length) / length);
                }
            }
            aim
        })
        .collect())
}

/// The faces of `round` (the faces round the point `v`) in two sides, where the fully sharp
/// edges `sharp` part them into exactly two: faces meeting at an edge from `v` that is not
/// sharp are on one side. `None` for one side or more than two.
fn two_sides(faces: &[Vec<usize>], round: &[usize], v: usize, sharp: &std::collections::BTreeSet<(usize, usize)>) -> Option<[Vec<usize>; 2]> {
    // The two points beside `v` on face `f`: the other ends of its edges from `v`.
    let beside = |f: usize| -> Option<[usize; 2]> {
        let face = faces.get(f)?;
        let at = face.iter().position(|&p| p == v)?;
        let after = face.get(at + 1).or_else(|| face.first())?;
        let before = at.checked_sub(1).map_or_else(|| face.last(), |k| face.get(k))?;
        Some([*after, *before])
    };
    // Two faces share a side when they meet at an edge from `v` that is not sharp.
    let joined = |f: usize, g: usize| {
        let (Some(a), Some(b)) = (beside(f), beside(g)) else {
            return false;
        };
        a.iter().any(|p| b.contains(p) && !sharp.contains(&(v.min(*p), v.max(*p))))
    };
    let mut left = round.to_vec();
    let mut sides: Vec<Vec<usize>> = Vec::new();
    while let Some(start) = left.pop() {
        let mut side = vec![start];
        let mut next = 0;
        while let Some(&f) = side.get(next) {
            next += 1;
            let (near, far): (Vec<_>, Vec<_>) = left.into_iter().partition(|&g| joined(f, g));
            side.extend(near);
            left = far;
        }
        sides.push(side);
    }
    <[Vec<usize>; 2]>::try_from(sides).ok()
}

/// Most rounds [`offset_limit`] takes. Each round shrinks the miss of a mode by `1 - λ`, `λ` its
/// eigenvalue of the limit-point matrix: 1/9 at the least on a regular grid, 1/12 on an open box
/// of one face a side, 0.027 round nested points of two and three edges, down to about 0.018
/// seen on an open sheet, where a miss takes about 38 rounds to halve. It is 0 on a closed box
/// of one face a side, which a Form can hold beside its open sheet: unless that box is even, no
/// controls give the wall there and the miss stops shrinking ([`STALLED_ROUNDS`]).
const OFFSET_ROUNDS: usize = 2000;

/// Rounds without the miss halving after which [`offset_limit`] stops and keeps the controls of
/// the round in which it last halved: well over the 38 rounds a halving takes at the least
/// eigenvalue seen above 0. Running on would only add the remaining miss to a mode the
/// limit points do not see (the closed box's alternating one), and the controls would drift.
const STALLED_ROUNDS: usize = 100;

/// The controls of a sheet, `points`, moved so that its limit points move by `aims`. `rows` is
/// the sheet's limit-point map: for each limit point, the controls it is made of and their
/// weights. The moves solve `rows` × moves = `aims` by Richardson's iteration: start with the
/// aims, then add each round what the limit points still miss. They are returned once no limit
/// point misses its aim by more than a millionth of `distance` (and 1e-11 mm), the first guess
/// untouched where it already does; so a flat sheet in a coordinate plane moves by exactly its
/// aims. Where the miss stops halving ([`STALLED_ROUNDS`]) or [`OFFSET_ROUNDS`] run out, the
/// moves of the round in which it last halved are returned: within a factor of two of the lowest
/// miss reached, and no worse than the aims themselves. The stop is for the whole sheet, so then
/// no limit point is exact, also on an open sheet beside the part that stalls.
///
/// # Errors
/// [`OffsetRefused`]: a distance, control, aim or weight that is not finite, a row
/// or aim count other than the controls', more controls than an editable cage has, rows with
/// more entries in all than an all-quad cage of that budget has, a row naming a control the
/// sheet does not have, and a miss that stops being finite.
pub fn offset_limit(points: &[Vec3], rows: &[Vec<(usize, f64)>], aims: &[Vec3], distance: f64) -> Result<Vec<Vec3>> {
    let n = points.len();
    if !distance.is_finite() || rows.len() != n || aims.len() != n || n > MAX_POINTS {
        return Err(bad("a limit offset needs a finite distance and one row and aim a control"));
    }
    // A limit point is made of the points of the faces round it: each quad adds at most its
    // four corners to each of its four corners' rows, 12 others in all.
    if rows.iter().map(Vec::len).sum::<usize>() > MAX_POINTS + 12 * MAX_FACES {
        return Err(bad("limit rows exceed the cage budget"));
    }
    if !points.iter().chain(aims).all(|&p| finite(p)) {
        return Err(bad("a limit offset needs finite controls and aims"));
    }
    if rows.iter().any(|row| row.iter().any(|&(j, w)| j >= n || !w.is_finite())) {
        return Err(bad("a limit row names a control the sheet does not have"));
    }
    let enough = 1e-6 * distance.abs() + 1e-11;
    let mut moves = aims.to_vec();
    // The miss and the moves of the round in which the miss last halved, and the rounds since.
    let mut best: Option<(f64, Vec<Vec3>)> = None;
    let mut stalled = 0;
    for _ in 0..OFFSET_ROUNDS {
        let misses: Vec<Vec3> = rows
            .iter()
            .zip(aims)
            .map(|(row, &aim)| aim - row.iter().fold(Vec3::ZERO, |reached, &(j, w)| reached + moves.get(j).copied().unwrap_or(Vec3::ZERO) * w))
            .collect();
        let worst = misses.iter().fold(0.0_f64, |w, m| w.max(m.length()));
        if !worst.is_finite() {
            return Err(bad("the controls for the limit offset are not finite"));
        }
        if worst <= enough {
            return Ok(points.iter().zip(&moves).map(|(&p, &m)| p + m).collect());
        }
        if best.as_ref().is_none_or(|(last, _)| worst <= 0.5 * last) {
            best = Some((worst, moves.clone()));
            stalled = 0;
        } else {
            stalled += 1;
            if stalled >= STALLED_ROUNDS {
                break;
            }
        }
        for (m, miss) in moves.iter_mut().zip(misses) {
            *m += miss;
        }
    }
    let kept = best.map_or(moves, |(_, kept)| kept);
    Ok(points.iter().zip(&kept).map(|(&p, &m)| p + m).collect())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::f64::consts::{PI, TAU};

    use scx_num::fmath as det;

    use super::*;

    #[test]
    fn a_limit_offset_moves_the_limit_points_by_the_aims_not_the_controls() {
        // A closed uniform cubic B-spline on a regular octagon of radius 10: each limit point is
        // (previous + 4 × own + next) / 6, on a circle of radius 10 k, k = (4 + 2 cos 45°) / 6
        // = 0.902369. Its offset by 2 has controls on radius 10 + 2 / k = 12.216388, by hand.
        let ring: Vec<Vec3> = (0..8)
            .map(|i| {
                let a = TAU * f64::from(i) / 8.0;
                Vec3::new(10.0 * det::cos(a), 10.0 * det::sin(a), 0.0)
            })
            .collect();
        let rows: Vec<Vec<(usize, f64)>> = (0..8).map(|i| vec![((i + 7) % 8, 1.0 / 6.0), (i, 4.0 / 6.0), ((i + 1) % 8, 1.0 / 6.0)]).collect();
        let limit = |p: &[Vec3]| -> Vec<Vec3> { (0..8).map(|i| (p[(i + 7) % 8] + p[i] * 4.0 + p[(i + 1) % 8]) / 6.0).collect() };
        let aims: Vec<Vec3> = ring.iter().map(|p| *p / 10.0 * 2.0).collect();
        let moved = offset_limit(&ring, &rows, &aims, 2.0).unwrap();
        for p in &moved {
            assert!((p.length() - 12.216_388).abs() < 1e-5, "{}", p.length());
        }
        // The limit points themselves: 2 farther out, on radius 9.023689 + 2.
        for p in limit(&moved) {
            assert!((p.length() - 11.023_689).abs() < 1e-5, "{}", p.length());
        }
        // Moved along the normals by the distance, as Thicken used to: 0.2 short of 2.
        let old: Vec<Vec3> = ring.iter().zip(&aims).map(|(p, a)| *p + *a).collect();
        assert!((limit(&old)[0].length() - 9.023_689 - 1.804_738).abs() < 1e-6);
        // Refused, never guessed.
        assert!(offset_limit(&ring, &rows, &aims[..7], 2.0).is_err());
        assert!(offset_limit(&ring, &rows[..7], &aims, 2.0).is_err());
        assert!(offset_limit(&ring, &rows, &aims, f64::NAN).is_err());
        let mut far = rows.clone();
        far[0][0].0 = 8;
        assert!(offset_limit(&ring, &far, &aims, 2.0).is_err());
        // A map whose iteration grows (a weight of 3 on a point's own control): the miss never
        // halves, so the first guess, the aims, is kept.
        let wild: Vec<Vec<(usize, f64)>> = (0..8).map(|i| vec![(i, 3.0)]).collect();
        let kept: Vec<Vec3> = ring.iter().zip(&aims).map(|(p, a)| *p + *a).collect();
        assert_eq!(offset_limit(&ring, &wild, &aims, 2.0).unwrap(), kept);
        // A map that misses a mode (two controls a point sees only as their mean: aims 1 and 3
        // apart can't both land): the miss halves no more after the first round, so the
        // controls of that round are kept and do not drift on in the mode it does not see.
        let pair = [Vec3::ZERO, Vec3::X];
        let mean = vec![vec![(0, 0.5), (1, 0.5)], vec![(0, 0.5), (1, 0.5)]];
        let apart = [Vec3::Z, Vec3::Z * 3.0];
        let stuck = offset_limit(&pair, &mean, &apart, 2.0).unwrap();
        assert_eq!(stuck, vec![pair[0] + apart[0], pair[1] + apart[1]]);
        // Rows longer in all than an all-quad cage of the budget has.
        let mut too_many = vec![vec![(0, 1.0)]; 8];
        too_many[0] = vec![(0, 0.0); MAX_POINTS + 12 * MAX_FACES + 1];
        assert!(offset_limit(&ring, &too_many, &aims, 2.0).is_err());
    }

    #[test]
    fn a_limit_offset_returns_its_first_guess_when_it_lands() {
        // Rows that sum to 1 on a sheet moved as a whole: the aims land as they are, to the bit.
        let points = [Vec3::ZERO, Vec3::X, Vec3::Y];
        let rows: Vec<Vec<(usize, f64)>> = (0..3).map(|_| vec![(0, 1.0 / 6.0), (1, 4.0 / 6.0), (2, 1.0 / 6.0)]).collect();
        let aims = [Vec3::Z * 0.1; 3];
        assert_eq!(offset_limit(&points, &rows, &aims, 0.1).unwrap(), points.map(|p| p + Vec3::Z * 0.1));
    }

    #[test]
    fn offset_aims_follow_the_area_normal_and_mitre_two_sharp_sides() {
        // Two unit squares folded 90° along the Y axis: one flat (normal +Z), one standing at
        // x = 0 (normal -X). Points 0 and 1 are on the fold.
        let points = [Vec3::ZERO, Vec3::Y, Vec3::new(-1.0, 0.0, 0.0), Vec3::new(-1.0, 1.0, 0.0), Vec3::Z, Vec3::new(0.0, 1.0, 1.0)];
        let faces = [vec![2, 0, 1, 3], vec![0, 4, 5, 1]];
        // Without a sharp edge the fold's points take the area normal: (-1, 0, 1) / √2.
        let plain = offset_aims(&points, &faces, &[], 6, 2.0).unwrap();
        assert!((plain[0] - Vec3::new(-1.0, 0.0, 1.0) * 2.0_f64.sqrt()).length() < 1e-12);
        assert_eq!(plain[2], Vec3::Z * 2.0);
        assert_eq!(plain[4], Vec3::X * -2.0);
        // A sharp fold: open ends, so the rim and the crease part each point's faces in two,
        // and the mitre (n1 + n2) × 2 / (1 + 0) lies 2 off both sides.
        let mitred = offset_aims(&points, &faces, &[[1, 0]], 6, 2.0).unwrap();
        assert_eq!(mitred[0], Vec3::new(-2.0, 0.0, 2.0));
        assert_eq!(mitred[1], Vec3::new(-2.0, 0.0, 2.0));
        assert_eq!(mitred[2], Vec3::Z * 2.0);
        // Ten micrometres a side the fold keeps its normals and its mitre, though its vector
        // areas, 1e-10, are shorter than the 1e-9 a unit vector takes.
        let small: Vec<Vec3> = points.iter().map(|&p| p * 1e-5).collect();
        let tiny = offset_aims(&small, &faces, &[], 6, 2e-5).unwrap();
        assert!((tiny[0] - Vec3::new(-1.0, 0.0, 1.0) * (2.0_f64.sqrt() * 1e-5)).length() < 1e-17);
        let tiny = offset_aims(&small, &faces, &[[1, 0]], 6, 2e-5).unwrap();
        assert!((tiny[0] - Vec3::new(-2e-5, 0.0, 2e-5)).length() < 1e-17);
        assert!((tiny[2] - Vec3::Z * 2e-5).length() < 1e-17);
        // Folded back to 150°: n1 · n2 = cos 150°, so the mitre would be 2 / sin 15° = 7.7 long;
        // it keeps twice the distance along the bisector.
        let (s, c) = (det::sin(PI / 6.0), det::cos(PI / 6.0));
        let mut back = points;
        back[4] = Vec3::new(-c, 0.0, s);
        back[5] = Vec3::new(-c, 1.0, s);
        let capped = offset_aims(&back, &faces, &[[0, 1]], 2, 2.0).unwrap();
        let bisector = unit(Vec3::Z + Vec3::new(-s, 0.0, -c)).unwrap();
        assert!((capped[0] - bisector * 4.0).length() < 1e-12);
        // The corner of a cube, three unit squares with normals -Z, -X, -Y meeting at the
        // origin, each edge from it sharp: three sides, so no mitre but the mean normal.
        let corner = [Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z, Vec3::X + Vec3::Y, Vec3::Y + Vec3::Z, Vec3::X + Vec3::Z];
        let three = [vec![0, 2, 4, 1], vec![0, 3, 5, 2], vec![0, 1, 6, 3]];
        let aim = offset_aims(&corner, &three, &[[0, 1], [2, 0], [0, 3]], 1, 2.0).unwrap();
        let mean = Vec3::new(-1.0, -1.0, -1.0) * (2.0 / 3.0_f64.sqrt());
        assert!((aim[0] - mean).length() < 1e-12);
        // Refused: no finite distance, more controls than points, a face of two corners.
        assert!(offset_aims(&points, &faces, &[], 6, f64::NAN).is_err());
        assert!(offset_aims(&points, &faces, &[], 7, 2.0).is_err());
        assert!(offset_aims(&points, &[vec![0, 1]], &[], 2, 2.0).is_err());
    }

    #[test]
    fn bound_aims_shorten_a_mitre_on_narrow_faces_and_turn_back_a_leaning_aim() {
        // The 90° fold of unit squares: flat (normal +Z) and standing at x = 0 (normal -X),
        // crease 0-1. Inside, the mitre (-2, 0, 2) steps 2 along both unit edges from point 0, so
        // it is shortened to the distance, along the bisector.
        let fold = [Vec3::ZERO, Vec3::Y, Vec3::new(-1.0, 0.0, 0.0), Vec3::new(-1.0, 1.0, 0.0), Vec3::Z, Vec3::new(0.0, 1.0, 1.0)];
        let faces = [vec![2, 0, 1, 3], vec![0, 4, 5, 1]];
        let mitre = Vec3::new(-2.0, 0.0, 2.0);
        let aims = [mitre, mitre, Vec3::Z * 2.0, Vec3::Z * 2.0, Vec3::X * -2.0, Vec3::X * -2.0];
        let bound = bound_aims(&fold, &faces, &[[0, 1]], &aims, 2.0).unwrap();
        let half = 2.0_f64.sqrt();
        assert!((bound[0] - Vec3::new(-half, 0.0, half)).length() < 1e-12);
        assert_eq!(&bound[2..], &aims[2..]);
        // On the crease, an aim 45° off both the cage's mitre and its normal (-1, 0, 1) turns
        // back to that mitre before it is shortened.
        let mut turned = aims;
        turned[1] = Vec3::Z * 2.0;
        let bound = bound_aims(&fold, &faces, &[[0, 1]], &turned, 2.0).unwrap();
        assert!((bound[1] - Vec3::new(-half, 0.0, half)).length() < 1e-12);
        // The same fold ten micrometres a side, every length scaled alike.
        let small: Vec<Vec3> = fold.iter().map(|&p| p * 1e-5).collect();
        let scaled: Vec<Vec3> = aims.iter().map(|&a| a * 1e-5).collect();
        let bound = bound_aims(&small, &faces, &[[0, 1]], &scaled, 2e-5).unwrap();
        assert!((bound[0] - Vec3::new(-half, 0.0, half) * 1e-5).length() < 1e-17);
        // Faces ten times wider: the mitre steps less than 0.75 of them and stays as it is;
        // outside the fold it steps away from them and stays too.
        let wide: Vec<Vec3> = fold.iter().map(|&p| p * 10.0).collect();
        assert_eq!(bound_aims(&wide, &faces, &[[0, 1]], &aims, 2.0).unwrap(), aims);
        let outside: Vec<Vec3> = aims.iter().map(|&a| a * -1.0).collect();
        assert_eq!(bound_aims(&fold, &faces, &[[0, 1]], &outside, -2.0).unwrap(), outside);
        // A flat square, normal +Z: an aim turned over, and one 45° off, move along +Z; one
        // 26.6° off stays.
        let square = [Vec3::ZERO, Vec3::X, Vec3::new(1.0, 1.0, 0.0), Vec3::Y];
        let leaning = [Vec3::Z * -2.0, Vec3::new(1.0, 0.0, 2.0), Vec3::new(half, 0.0, half), Vec3::Z * 2.0];
        let bound = bound_aims(&square, &[vec![0, 1, 2, 3]], &[], &leaning, 2.0).unwrap();
        assert_eq!(bound, vec![Vec3::Z * 2.0, leaning[1], Vec3::Z * 2.0, Vec3::Z * 2.0]);
        // Refused: no finite distance, an aim count other than the points'.
        assert!(bound_aims(&square, &[vec![0, 1, 2, 3]], &[], &leaning, f64::NAN).is_err());
        assert!(bound_aims(&square, &[vec![0, 1, 2, 3]], &[], &leaning[..3], 2.0).is_err());
    }
}
