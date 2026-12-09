//! Where a set's pieces stand, for the app that builds it: whether a picked circle is a gear's,
//! a gear's frame in its body's, how far a gear's face reaches along its body's axis, whether a
//! point lies on a picked line, and the grid and size of a box a check samples. The app holds
//! the state and makes the choices; the vector maths is here.

use crate::axes::{Axis, dot, len, mul, sub};
use crate::drivetrain::Line3;
use crate::plan::Frame;

type V = [f64; 3];

/// The unit vector along `v`: `None` unless its length is finite and above 1e-9.
pub fn direction(v: V) -> Option<V> {
    let l = len(v);
    (l > 1e-9 && l.is_finite()).then(|| [v[0] / l, v[1] / l, v[2] / l])
}

/// Whether the circle at `c` square to `n` is concentric with the gear at `centre` turning about
/// `axis`: its centre within `tol` of the gear's, its plane square to the same axis (either way
/// round).
pub fn concentric(centre: V, axis: V, c: V, n: V, tol: f64) -> bool {
    let parallel = match (direction(axis), direction(n)) {
        (Some(a), Some(b)) => dot(a, b).abs() >= 1.0 - 1e-6,
        _ => false,
    };
    len(sub(centre, c)) <= tol && parallel
}

/// The frame of a gear at `centre` turning about `axis` (world), in the frame of the body it is
/// built in: its origin at the centre, its z along the axis. `None` for an axis of no length.
pub fn gear_frame(body: &Frame, centre: V, axis: V) -> Option<Frame> {
    let (fx, fy, fz) = (body.x, body.y(), body.z);
    let local = |p: V| [dot(p, fx), dot(p, fy), dot(p, fz)];
    let z = local(direction(axis)?);
    let e = if z[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
    let x = direction(sub(e, mul(z, dot(e, z))))?;
    Some(Frame { origin: local(sub(centre, body.origin)), x, z })
}

/// How far `p` is from `centre` along `axis` (world z for an axis of no length).
pub fn along_axis(centre: V, axis: V, p: V) -> f64 {
    dot(sub(p, centre), direction(axis).unwrap_or([0.0, 0.0, 1.0]))
}

/// Where the face of a gear at `centre` turning about `axis` (world) reaches along the z of the
/// body frame `body`, from its centre's place on it, least first: `a` to its side A (along its
/// axis) and `b` to its side B. `None` for an axis of no length.
pub fn face_reach(body: &Frame, centre: V, axis: V, a: f64, b: f64) -> Option<(f64, f64)> {
    let u = direction(axis)?;
    let o = dot(sub(centre, body.origin), body.z);
    let s = dot(u, body.z);
    let (e0, e1) = (o - s * b, o + s * a);
    Some((e0.min(e1), e0.max(e1)))
}

/// Whether two frames stand on one axis: the same origin (within 1e-6) and the same z (within
/// 1e-9), each summed over the coordinates.
pub fn same_axis(a: &Frame, b: &Frame) -> bool {
    let apart: f64 = sub(a.origin, b.origin).iter().map(|d| d.abs()).sum();
    let turned: f64 = sub(a.z, b.z).iter().map(|d| d.abs()).sum();
    turned < 1e-9 && apart < 1e-6
}

/// Whether `p` lies within `tol` of the endless line through `line`'s ends (never for a line
/// whose ends are one point).
pub fn on_line(line: &Line3, p: V, tol: f64) -> bool {
    Axis::new(line.a, sub(line.b, line.a)).is_some_and(|axis| len(sub(p, axis.foot(p))) < tol)
}

/// Points on an `n` × `n` × `n` grid through the box from `min` of size `size`, one at the
/// middle of each cell, x varying fastest.
pub fn box_grid(min: V, size: V, n: usize) -> Vec<V> {
    let at = |i: usize| (i as f64 + 0.5) / n as f64;
    (0..n.pow(3))
        .map(|k| {
            let (i, j, l) = (k % n, (k / n) % n, k / (n * n));
            [min[0] + size[0] * at(i), min[1] + size[1] * at(j), min[2] + size[2] * at(l)]
        })
        .collect()
}

/// The volume of a box of size `size` (a side of less than nothing counts as none).
pub fn box_volume(size: V) -> f64 {
    size[0].max(0.0) * size[1].max(0.0) * size[2].max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gear_frame_is_the_gears_place_in_its_body() {
        let body = Frame { origin: [10.0, 0.0, 0.0], x: [0.0, 1.0, 0.0], z: [0.0, 0.0, 1.0] };
        let f = gear_frame(&body, [10.0, 5.0, 2.0], [0.0, 0.0, 3.0]).unwrap();
        assert_eq!(f.origin, [5.0, 0.0, 2.0]);
        assert_eq!(f.z, [0.0, 0.0, 1.0]);
        assert_eq!(f.x, [1.0, 0.0, 0.0]);
        assert!(gear_frame(&body, [0.0; 3], [0.0; 3]).is_none());
        let reach = face_reach(&body, [10.0, 5.0, 2.0], [0.0, 0.0, -1.0], 3.0, 1.0).unwrap();
        assert_eq!(reach, (-1.0, 3.0));
        assert_eq!(along_axis([0.0; 3], [0.0, 0.0, 2.0], [1.0, 1.0, 4.0]), 4.0);
    }

    #[test]
    fn circles_lines_and_boxes() {
        assert!(concentric([1.0, 2.0, 3.0], [0.0, 0.0, 1.0], [1.0, 2.0, 3.0], [0.0, 0.0, -2.0], 1e-6));
        assert!(!concentric([1.0, 2.0, 3.0], [0.0, 0.0, 1.0], [1.0, 2.0, 3.0], [0.0, 1.0, 0.0], 1e-6));
        let line = Line3 { a: [0.0; 3], b: [2.0, 0.0, 0.0] };
        assert!(on_line(&line, [5.0, 0.0, 0.0], 1e-6) && !on_line(&line, [5.0, 1e-3, 0.0], 1e-6));
        assert!(!on_line(&Line3 { a: [1.0; 3], b: [1.0; 3] }, [1.0; 3], 1e-6));
        let grid = box_grid([0.0; 3], [2.0, 4.0, 6.0], 2);
        assert_eq!(grid.len(), 8);
        assert_eq!(grid[1], [1.5, 1.0, 1.5]);
        assert_eq!(box_volume([2.0, 3.0, -1.0]), 0.0);
        assert_eq!(box_volume([2.0, 3.0, 4.0]), 24.0);
        let (a, mut b) = (Frame::at([1.0, 2.0, 3.0]), Frame::at([1.0, 2.0, 3.0]));
        assert!(same_axis(&a, &b));
        b.origin[2] += 1e-3;
        assert!(!same_axis(&a, &b));
    }
}
