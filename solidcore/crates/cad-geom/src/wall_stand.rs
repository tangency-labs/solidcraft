//! Where a handle for a thin wall's thickness stands on the curves the wall runs along, and how
//! far the wall can grow inwards before it closes what it goes round.

use crate::profile::{Loop2Geom as _, Region2Geom as _, Seg2Geom as _, trim_open_path};
use crate::vec_geom::Vec2Geom as _;
use cad_values::{Loop2, Region2, Seg2, Vec2};

/// The longest of `segs`, the first of equally long ones. `None` without one of a finite length
/// above zero.
#[must_use]
pub fn longest(segs: impl IntoIterator<Item = Seg2>) -> Option<Seg2> {
    let mut best: Option<(f64, Seg2)> = None;
    for seg in segs {
        let length = seg.length();
        // Pieces that differ by rounding alone count as equally long.
        let longer = best
            .as_ref()
            .is_none_or(|(most, _)| length > most * (1.0 + 1e-9));
        if length.is_finite() && length > 0.0 && longer {
            best = Some((length, seg));
        }
    }
    best.map(|(_, seg)| seg)
}

/// The point of `seg` that lies `past` (a length along the curve, either way) from its middle, as
/// far as a quarter of the segment from either end, with the unit direction to the segment's left
/// there. `None` where the segment has no direction, or a value is not finite.
#[must_use]
pub fn beside_middle(seg: &Seg2, past: f64) -> Option<(Vec2, Vec2)> {
    let length = seg.length();
    if !(length.is_finite() && length > 0.0 && past.is_finite()) {
        return None;
    }
    // By length, not by the parameter: a free-form curve runs through its parameter unevenly.
    let before = length * (0.5 + (past / length).clamp(-0.25, 0.25));
    let (rest, _) = trim_open_path(&[(*seg, 0)], [before, 0.0])
        .or_else(|| trim_round(seg, before))?
        .into_iter()
        .next()?;
    let at = rest.start();
    let left = rest.start_tangent().normalized()?.perp();
    [at.x, at.y, left.x, left.y]
        .iter()
        .all(|v| v.is_finite())
        .then_some((at, left))
}

/// [`trim_open_path`] of a segment that ends where it starts, which that takes for no open path:
/// of its two halves.
fn trim_round(seg: &Seg2, before: f64) -> Option<Vec<(Seg2, usize)>> {
    let (first, second) = seg.split_half();
    let half = first.length();
    if before < half {
        trim_open_path(&[(first, 0)], [before, 0.0])
    } else {
        trim_open_path(&[(second, 0)], [before - half, 0.0])
    }
}

/// How thick a wall along `walls` can grow to the left and to the right of them before it fills
/// one of `faces`, the outlines of what they enclose: for each side the radius of the largest
/// circle, to about a thousandth, in the narrowest face the wall grows into on that side. Infinite
/// where it grows into none. `stubs` are the pieces that may end inside a face, which leave it less
/// room. Points within `tol` are one.
#[must_use]
pub fn rooms(faces: &[Loop2], walls: &[Seg2], stubs: &[Seg2], tol: f64) -> [f64; 2] {
    let boxes: Vec<_> = walls.iter().map(|w| w.bounds().inflated(tol)).collect();
    let on = |w: &Seg2, p: Vec2| w.point_at(w.closest_param(p)).dist(p) <= tol;
    let mut rooms = [f64::INFINITY; 2];
    for face in faces {
        let face = face.ccw();
        // The face is to the left of its outline: a wall run the same way grows into it to its
        // left, one run the other way to its right.
        let (mut left, mut right) = (false, false);
        for s in &face.segs {
            let (p, way) = (s.mid(), s.derivative(0.5));
            for (w, _) in walls
                .iter()
                .zip(&boxes)
                .filter(|(w, b)| b.contains(p) && on(w, p))
            {
                let same = w.derivative(w.closest_param(p)).dot(way) > 0.0;
                left |= same;
                right |= !same;
            }
        }
        if !(left || right) {
            continue;
        }
        let mut region = Region2 {
            outer: face,
            holes: Vec::new(),
        };
        let around = region.bounds();
        let prepared = region.prepared();
        let ends_inside = |s: &&Seg2| {
            let p = s.mid();
            around.contains(p)
                && prepared.contains(p)
                && !region.outer.segs.iter().any(|w| on(w, p))
        };
        // There and back, a piece takes no area and still keeps a circle off it.
        let holes = stubs
            .iter()
            .filter(ends_inside)
            .map(|s| Loop2 {
                segs: vec![*s, s.reversed()],
            })
            .collect();
        region.holes = holes;
        let room = region.inradius(1e-3);
        for (least, _) in rooms
            .iter_mut()
            .zip([left, right])
            .filter(|(_, into)| *into)
        {
            *least = least.min(room);
        }
    }
    rooms
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(a: [f64; 2], b: [f64; 2]) -> Seg2 {
        Seg2::Line {
            a: Vec2::new(a[0], a[1]),
            b: Vec2::new(b[0], b[1]),
        }
    }

    #[test]
    fn the_longest_piece_is_the_first_of_equal_ones() {
        let (short, first, second) = (
            line([0.0, 0.0], [1.0, 0.0]),
            line([1.0, 0.0], [1.0, 5.0]),
            line([1.0, 5.0], [6.0, 5.0]),
        );
        assert_eq!(longest([short, first, second]), Some(first));
        assert_eq!(longest([]), None);
        assert_eq!(longest([line([2.0, 2.0], [2.0, 2.0])]), None);
        assert_eq!(
            longest([line([0.0, 0.0], [f64::NAN, 0.0]), short]),
            Some(short)
        );
    }

    #[test]
    fn a_stand_lies_on_the_piece_and_points_to_its_left() {
        // Along +x the left is +y.
        let seg = line([0.0, 0.0], [20.0, 0.0]);
        let (x, y) = (Vec2::new(10.0, 0.0), Vec2::new(0.0, 1.0));
        assert_eq!(beside_middle(&seg, 0.0), Some((x, y)));
        assert_eq!(beside_middle(&seg, 3.0), Some((Vec2::new(13.0, 0.0), y)));
        // No nearer to an end than a quarter of the piece.
        assert_eq!(beside_middle(&seg, -50.0), Some((Vec2::new(5.0, 0.0), y)));
        // A half circle about the origin, counter-clockwise: its left is its centre.
        let arc = Seg2::Arc {
            center: Vec2::new(0.0, 0.0),
            radius: 4.0,
            start: 0.0,
            sweep: std::f64::consts::PI,
        };
        let (at, left) = beside_middle(&arc, 0.0).expect("a stand");
        assert!((at - Vec2::new(0.0, 4.0)).length() < 1e-9);
        assert!((left - Vec2::new(0.0, -1.0)).length() < 1e-9);
    }

    #[test]
    fn no_stand_without_a_direction() {
        assert_eq!(beside_middle(&line([1.0, 1.0], [1.0, 1.0]), 0.0), None);
        assert_eq!(
            beside_middle(&line([0.0, 0.0], [f64::INFINITY, 0.0]), 0.0),
            None
        );
        assert_eq!(beside_middle(&line([0.0, 0.0], [1.0, 0.0]), f64::NAN), None);
    }

    /// A cubic along the x axis that runs unevenly: x = 30 t³, so its middle by length, 15, is at
    /// t = 0.79, not 0.5 (x = 3.75).
    #[test]
    fn a_stand_goes_by_length_on_a_curve_that_runs_unevenly() {
        let seg = Seg2::Cubic {
            p0: Vec2::new(0.0, 0.0),
            p1: Vec2::new(0.0, 0.0),
            p2: Vec2::new(0.0, 0.0),
            p3: Vec2::new(30.0, 0.0),
        };
        for (past, x) in [(0.0, 15.0), (4.0, 19.0), (-4.0, 11.0), (50.0, 22.5)] {
            let (at, left) = beside_middle(&seg, past).expect("a stand");
            assert!((at - Vec2::new(x, 0.0)).length() < 1e-6, "{past}: {at:?}");
            assert!((left - Vec2::new(0.0, 1.0)).length() < 1e-9);
        }
        // A whole circle, its middle opposite its start.
        let circle = Seg2::Arc {
            center: Vec2::new(0.0, 0.0),
            radius: 4.0,
            start: 0.0,
            sweep: std::f64::consts::TAU,
        };
        let (at, left) = beside_middle(&circle, 0.0).expect("a stand");
        assert!((at - Vec2::new(-4.0, 0.0)).length() < 1e-9, "{at:?}");
        assert!((left - Vec2::new(1.0, 0.0)).length() < 1e-9, "{left:?}");
    }

    /// Two rooms, 20 x 20 and 6 x 20, either side of the wall x = 20 that runs up between them.
    #[test]
    fn a_wall_has_the_room_of_the_faces_it_grows_into() {
        let rect = |x0: f64, x1: f64| {
            let c = [[x0, 0.0], [x1, 0.0], [x1, 20.0], [x0, 20.0]];
            Loop2 {
                segs: vec![
                    line(c[0], c[1]),
                    line(c[1], c[2]),
                    line(c[2], c[3]),
                    line(c[3], c[0]),
                ],
            }
        };
        let near = |got: [f64; 2], want: [f64; 2]| {
            for (g, w) in got.into_iter().zip(want) {
                assert!(g == w || (g - w).abs() < 1e-2, "{got:?} against {want:?}");
            }
        };
        let square = rect(0.0, 20.0);
        // All round and counter-clockwise: only the left goes in.
        near(
            rooms(std::slice::from_ref(&square), &square.segs, &[], 1e-6),
            [10.0, f64::INFINITY],
        );
        let up = [line([20.0, 0.0], [20.0, 20.0])];
        near(
            rooms(&[square.clone(), rect(20.0, 26.0)], &up, &[], 1e-6),
            [10.0, 3.0],
        );
        // A stub from the middle of the left side to the middle of the square halves its height.
        let stub = [line([0.0, 10.0], [10.0, 10.0])];
        let walls: Vec<Seg2> = square.segs.iter().chain(&stub).copied().collect();
        let [left, _] = rooms(&[square], &walls, &stub, 1e-6);
        // The largest circle touches the stub's end and the far corners' two sides:
        // it is the one through (10, 10) that touches x = 20 and y = 0: r = 20 - x = y.
        let r = 10.0 * (2.0 - std::f64::consts::SQRT_2);
        assert!((left - r).abs() < 1e-2, "{left} against {r}");
        assert_eq!(rooms(&[], &up, &[], 1e-6), [f64::INFINITY; 2]);
    }
}
