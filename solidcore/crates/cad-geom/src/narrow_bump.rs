//! A narrow bump in an otherwise flat spline face: a wall drawn with a spline whose points all lie
//! on a line but for a few (#36318). A round, a bevel or an offset must follow the bump, which
//! bends far more sharply than the rest of the face, so a caller names it when one is refused.

use crate::vector::{cross, dot, length_and_unit};

/// The most control points along either direction that may be off the plane, one for each this many:
/// a face with more is a curved face, not a flat one with a narrow bump.
const ONE_IN: usize = 10;

/// Where a spline face that is flat but for a narrow bump has it, on its plane under the middle of
/// the bump: `points` are the face's control points, `count[0]` rows of `count[1]`, and one within
/// `tol` of the plane of the net's corners is flat. None for a face flat all over, for one curved
/// over more than a tenth of its points along each direction, and for one whose ends are off.
///
/// The control points tell: a piece of the surface lies within the hull of its own few, so away
/// from those off the plane the face is flat.
#[must_use]
pub fn narrow_bump(points: &[[f64; 3]], count: [usize; 2], tol: f64) -> Option<[f64; 3]> {
    let [rows, columns] = count;
    if rows < 2 || columns < 2 || points.len() != rows.checked_mul(columns)? {
        return None;
    }
    let at = |i: usize, j: usize| points.get(i * columns + j).copied();
    let origin = at(0, 0)?;
    let from = |p: [f64; 3]| [p[0] - origin[0], p[1] - origin[1], p[2] - origin[2]];
    let across = cross(from(at(rows - 1, 0)?), from(at(0, columns - 1)?));
    let (_, normal) = length_and_unit(across)?;
    let (mut off_rows, mut off_columns) = (vec![false; rows], vec![false; columns]);
    let (mut sum, mut n) = ([0.0; 3], 0_usize);
    for (i, row) in points.chunks(columns).enumerate() {
        for (j, &p) in row.iter().enumerate() {
            let height = dot(from(p), normal);
            if height.abs() <= tol {
                continue;
            }
            if let (Some(r), Some(c)) = (off_rows.get_mut(i), off_columns.get_mut(j)) {
                (*r, *c) = (true, true);
            }
            for ((s, x), a) in sum.iter_mut().zip(p).zip(normal) {
                *s += x - height * a;
            }
            n += 1;
        }
    }
    let few = |off: &[bool]| off.iter().filter(|o| **o).count() * ONE_IN <= off.len();
    let inside = |off: &[bool]| off.first() == Some(&false) && off.last() == Some(&false);
    let narrow = [&off_rows, &off_columns]
        .into_iter()
        .any(|off| few(off) && inside(off));
    (n > 0 && narrow && sum.iter().all(|x| x.is_finite())).then(|| sum.map(|x| x / n as f64))
}

#[cfg(test)]
mod tests {
    use super::narrow_bump;

    /// A wall 8 long and 10 high on y = 0, `n` points along it, those in `raised` 0.3 off.
    fn wall(n: usize, raised: &[usize]) -> Vec<[f64; 3]> {
        (0..n)
            .flat_map(|i| {
                let y = if raised.contains(&i) { 0.3 } else { 0.0 };
                let x = 8.0 * i as f64 / (n - 1) as f64;
                [[x, y, 0.0], [x, y, 10.0]]
            })
            .collect()
    }

    /// One raised point of 201 is a narrow bump, on the wall's plane half way up at that point;
    /// however low, down to the tolerance.
    #[test]
    fn a_raised_point_in_a_straight_side_is_found_where_it_is() {
        let at = narrow_bump(&wall(201, &[71]), [201, 2], 1e-6).unwrap();
        for (got, want) in at.into_iter().zip([2.84, 0.0, 5.0]) {
            assert!((got - want).abs() < 1e-12, "{at:?}");
        }
        assert_eq!(narrow_bump(&wall(201, &[71]), [201, 2], 0.3), None);
    }

    /// A flat wall has none, nor has one curved along much of its length or at its end, and a net
    /// that doesn't match its count tells nothing.
    #[test]
    fn a_flat_or_a_curved_face_has_none() {
        assert_eq!(narrow_bump(&wall(201, &[]), [201, 2], 1e-6), None);
        let much: Vec<usize> = (60..90).collect();
        assert_eq!(narrow_bump(&wall(201, &much), [201, 2], 1e-6), None);
        assert_eq!(narrow_bump(&wall(5, &[2]), [5, 2], 1e-6), None);
        assert_eq!(narrow_bump(&wall(201, &[71]), [200, 2], 1e-6), None);
        assert_eq!(narrow_bump(&[], [0, 0], 1e-6), None);
    }
}
