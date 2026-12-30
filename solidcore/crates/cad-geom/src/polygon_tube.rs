//! A thin tube along a polyline, as a closed polygon mesh: how a curve is shown by a program that
//! draws surfaces only.

use crate::vector::{add, cross, dot, scaled, sub, unit};

/// A tube's points and its faces, anticlockwise from outside.
pub type Tube = (Vec<[f64; 3]>, Vec<Vec<u32>>);

/// A direction square to the unit vector `along`.
fn square_to(along: [f64; 3]) -> Option<[f64; 3]> {
    let [x, y, z] = along.map(f64::abs);
    let axis = if x <= y && x <= z {
        [1.0, 0.0, 0.0]
    } else if y <= z {
        [0.0, 1.0, 0.0]
    } else {
        [0.0, 0.0, 1.0]
    };
    unit(cross(along, axis))
}

/// The tube of `radius` with `sides` sides along `path`, closed on itself when the path ends where
/// it starts and capped when it does not. `None` for a path with no length, or for fewer than three
/// sides.
#[must_use]
pub fn tube(path: &[[f64; 3]], radius: f64, sides: u32) -> Option<Tube> {
    let mut path = path.to_vec();
    path.dedup();
    let closed = path.len() > 3 && path.first() == path.last();
    if closed {
        path.pop();
    }
    if path.len() < 2 || sides < 3 || !(radius.is_finite() && radius > 0.0) {
        return None;
    }
    let count = path.len();
    let at = |i: usize| path.get(i % count).copied().unwrap_or_default();
    // The direction at each point: half way between those of the two sides that meet there.
    let sides_of = |i: usize| {
        let before = (closed || i > 0)
            .then(|| unit(sub(at(i), at(i + count - 1))))
            .flatten();
        let after = (closed || i + 1 < count)
            .then(|| unit(sub(at(i + 1), at(i))))
            .flatten();
        (before, after)
    };
    let mut points = Vec::with_capacity(count * sides as usize);
    let mut across = [0.0; 3];
    for i in 0..count {
        let along = match sides_of(i) {
            // A path that turns straight back has no direction between.
            (Some(a), Some(b)) => unit(add(a, b)).unwrap_or(b),
            (Some(a), None) | (None, Some(a)) => a,
            (None, None) => return None,
        };
        // The last ring's direction, brought square to this one's: the tube does not twist.
        across =
            unit(sub(across, scaled(along, dot(across, along)))).or_else(|| square_to(along))?;
        let other = cross(along, across);
        for side in 0..sides {
            let turn = std::f64::consts::TAU * f64::from(side) / f64::from(sides);
            let (sin, cos) = (crate::det::sin(turn), crate::det::cos(turn));
            points.push(add(
                at(i),
                add(scaled(across, radius * cos), scaled(other, radius * sin)),
            ));
        }
    }
    let rings = u32::try_from(count).ok()?;
    let mut faces = Vec::with_capacity(points.len() + 2);
    let mut wall = |from: u32, to: u32, turned: u32| {
        for side in 0..sides {
            let next = (side + 1) % sides;
            faces.push(vec![
                from * sides + side,
                from * sides + next,
                to * sides + (next + turned) % sides,
                to * sides + (side + turned) % sides,
            ]);
        }
    };
    for ring in 1..rings {
        wall(ring - 1, ring, 0);
    }
    if closed {
        // The last ring meets the first where it is turned least against it.
        let start = |k: u32| points.get(k as usize).copied().unwrap_or_default();
        let last = start((rings - 1) * sides);
        let gap = |k: u32| {
            let d = sub(sub(start(k), at(0)), sub(last, at(count - 1)));
            dot(d, d)
        };
        let turned = (0..sides).min_by(|a, b| gap(*a).total_cmp(&gap(*b)))?;
        wall(rings - 1, 0, turned);
    } else {
        faces.push((0..sides).rev().collect());
        faces.push((0..sides).map(|s| (rings - 1) * sides + s).collect());
    }
    Some((points, faces))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::polygon_shell::groups_close;

    fn volume((points, faces): &Tube) -> f64 {
        let at = |i: u32| points[i as usize];
        let cone = |a, b, c| dot(at(a), cross(at(b), at(c))) / 6.0;
        faces
            .iter()
            .map(|f| {
                (2..f.len())
                    .map(|i| cone(f[0], f[i - 1], f[i]))
                    .sum::<f64>()
            })
            .sum()
    }

    fn closed((points, faces): &Tube) -> bool {
        let starts: Vec<u32> = std::iter::once(0)
            .chain(faces.iter().scan(0, |at, f| {
                *at += f.len() as u32;
                Some(*at)
            }))
            .collect();
        groups_close(points, &starts, &faces.concat(), |_| 0)
    }

    /// A square tube's volume is its section, 2 r², times its length.
    #[test]
    fn a_straight_tube_is_a_closed_prism() {
        let made = tube(
            &[[1.0, 2.0, 3.0], [1.0, 2.0, 3.0], [1.0, 2.0, 13.0]],
            0.5,
            4,
        )
        .unwrap();
        assert_eq!((made.0.len(), made.1.len()), (8, 6));
        assert!(closed(&made) && (volume(&made) - 5.0).abs() < 1e-12);
    }

    /// A ring of many short sides: close to the section times the length round it (Pappus).
    #[test]
    fn a_ring_closes_on_itself_without_caps() {
        let n = 90;
        let ring: Vec<[f64; 3]> = (0..=n)
            .map(|i| std::f64::consts::TAU * f64::from(i % n) / f64::from(n))
            .map(|a| [10.0 * crate::det::cos(a), 10.0 * crate::det::sin(a), 0.0])
            .collect();
        let made = tube(&ring, 0.2, 6).unwrap();
        assert_eq!(made.1.len(), 90 * 6);
        let section = 6.0 / 2.0 * 0.04 * crate::det::sin(std::f64::consts::TAU / 6.0);
        let want = section * std::f64::consts::TAU * 10.0;
        assert!(closed(&made) && (volume(&made) / want - 1.0).abs() < 2e-3);
    }

    #[test]
    fn a_path_in_space_and_one_that_turns_back_are_closed_too() {
        let bent = [
            [0.0; 3],
            [5.0, 0.0, 0.0],
            [5.0, 5.0, 0.0],
            [5.0, 5.0, 5.0],
            [0.0, 5.0, 5.0],
            [0.0; 3],
        ];
        assert!(closed(&tube(&bent, 0.1, 6).unwrap()));
        let back = [[0.0; 3], [5.0, 0.0, 0.0], [0.0; 3]];
        assert!(tube(&back, 0.1, 6).is_some());
        assert!(tube(&[[1.0; 3], [1.0; 3]], 0.1, 6).is_none());
        assert!(tube(&bent, f64::NAN, 6).is_none() && tube(&bent, 0.1, 2).is_none());
    }
}
