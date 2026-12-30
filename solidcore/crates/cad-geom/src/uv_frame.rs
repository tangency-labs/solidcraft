//! Where an image lies on texture coordinates, as scene files (FBX) store it: a
//! scale, then a turn, then a shift in the plane of the coordinates.

use crate::det::DetMath;

/// A map of texture coordinates: `scale` along U and V, then `turn` (radians, from U towards V),
/// then `offset`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UvFrame {
    /// The factor along U and V.
    pub scale: [f64; 2],
    /// The angle turned by, from U towards V.
    pub turn: f64,
    /// Where the origin goes.
    pub offset: [f64; 2],
}

impl UvFrame {
    /// The map that moves nothing.
    pub const IDENTITY: Self = Self {
        scale: [1.0; 2],
        turn: 0.0,
        offset: [0.0; 2],
    };

    /// Where the coordinates `at` go.
    #[must_use]
    pub fn apply(&self, at: [f64; 2]) -> [f64; 2] {
        let [u, v] = turned([at[0] * self.scale[0], at[1] * self.scale[1]], self.turn);
        [u + self.offset[0], v + self.offset[1]]
    }

    /// The map back. `None` when this one flattens the coordinates, or when it is not a scale, a
    /// turn and a shift: one that turns after scaling U and V to different lengths skews them on the
    /// way back, unless it turns by quarters.
    #[must_use]
    pub fn inverse(&self) -> Option<Self> {
        let [u, v] = self.scale;
        if u == 0.0 || v == 0.0 {
            return None;
        }
        let (scale, turn) = if self.turn == 0.0 || u == v {
            ([1.0 / u, 1.0 / v], -self.turn)
        } else {
            // Where the turn back, then the scales back, take U and V. A scale and a turn leave them
            // square to each other.
            let [to_u, to_v] = [[1.0, 0.0], [0.0, 1.0]].map(|axis| {
                let [x, y] = turned(axis, -self.turn);
                [x / u, y / v]
            });
            let lengths = [to_u, to_v].map(|[x, y]| x.det_hypot(y));
            let dot = to_u[0] * to_v[0] + to_u[1] * to_v[1];
            if dot.abs() > 1e-9 * lengths[0] * lengths[1] {
                return None;
            }
            // V turned over is a scale below zero.
            let over = to_u[0] * to_v[1] - to_u[1] * to_v[0] < 0.0;
            let v = if over { -lengths[1] } else { lengths[1] };
            ([lengths[0], v], to_u[1].det_atan2(to_u[0]))
        };
        let [x, y] = Self {
            scale,
            turn,
            offset: [0.0; 2],
        }
        .apply(self.offset);
        let out = Self {
            scale,
            turn,
            offset: [-x, -y],
        };
        out.is_finite().then_some(out)
    }

    /// Whether every number in it is finite.
    #[must_use]
    pub fn is_finite(&self) -> bool {
        let [[a, b], [c, d]] = [self.scale, self.offset];
        [a, b, c, d, self.turn].iter().all(|v| v.is_finite())
    }
}

fn turned([u, v]: [f64; 2], by: f64) -> [f64; 2] {
    let (sin, cos) = by.det_sin_cos();
    [cos * u - sin * v, sin * u + cos * v]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::FRAC_PI_2;

    fn close(a: [f64; 2], b: [f64; 2]) {
        assert!(
            (a[0] - b[0]).abs() < 1e-12 && (a[1] - b[1]).abs() < 1e-12,
            "{a:?} {b:?}"
        );
    }

    #[test]
    fn a_map_scales_then_turns_then_shifts() {
        let map = UvFrame {
            scale: [2.0, 3.0],
            turn: FRAC_PI_2,
            offset: [10.0, 20.0],
        };
        // (1, 1) is (2, 3), a quarter turn from U towards V makes that (-3, 2).
        close(map.apply([1.0, 1.0]), [7.0, 22.0]);
        assert_eq!(UvFrame::IDENTITY.apply([0.3, 0.7]), [0.3, 0.7]);
    }

    #[test]
    fn an_inverse_undoes_the_map_unless_it_would_skew() {
        for map in [
            UvFrame {
                scale: [2.0, -0.5],
                turn: 0.0,
                offset: [0.25, 0.5],
            },
            UvFrame {
                scale: [4.0, 4.0],
                turn: 0.7,
                offset: [0.25, -3.0],
            },
            // One side turned over, and quarter turns of sides of different lengths.
            UvFrame {
                scale: [2.0, -2.0],
                turn: 0.7,
                offset: [0.25, -3.0],
            },
            UvFrame {
                scale: [2.0, 5.0],
                turn: FRAC_PI_2,
                offset: [1.0, 2.0],
            },
            UvFrame {
                scale: [-2.0, 5.0],
                turn: -FRAC_PI_2,
                offset: [1.0, 2.0],
            },
        ] {
            let back = map.inverse().unwrap();
            for at in [[0.0, 0.0], [1.0, 0.0], [0.2, -5.0]] {
                close(back.apply(map.apply(at)), at);
            }
        }
        let turned = UvFrame {
            scale: [1.0, 2.0],
            turn: 0.7,
            offset: [0.0; 2],
        };
        assert_eq!(turned.inverse(), None);
        let flat = UvFrame {
            scale: [0.0, 1.0],
            ..UvFrame::IDENTITY
        };
        assert_eq!(flat.inverse(), None);
        let tiny = UvFrame {
            scale: [f64::MIN_POSITIVE / 4.0, 1.0],
            offset: [1.0, 0.0],
            ..UvFrame::IDENTITY
        };
        assert_eq!(tiny.inverse(), None, "not a number to write");
    }
}
