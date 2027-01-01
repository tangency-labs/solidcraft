//! The foot of a tube that stands on another one (a T-, Y- or K-connection), read place by place round it: in the
//! plane square to the standing tube's outer edge there, the angles between the two and how the end is cut.

use crate::det::DetMath;
use crate::vector::{add, cross, dot, length, scaled, sub, unit};

type P3 = [f64; 3];

/// The point `d` along the unit `way` from `from`.
#[must_use]
pub fn on_ray(from: P3, way: P3, d: f64) -> P3 {
    add(from, scaled(way, d))
}

/// One place on the outer edge of the standing tube's foot, where its outer face ends.
#[derive(Clone, Copy, Debug)]
pub struct BranchToe {
    /// The place itself.
    pub at: P3,
    along: P3,
    /// Out of the tube, square to the edge.
    pub out: P3,
    up: P3,
}

/// The foot at one place, angles in radians.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BranchFoot {
    /// Between the outsides of the two tubes, on the open side.
    pub dihedral: f64,
    /// Between the cut and the outside of the tube stood on; 0 for one that does not open.
    pub included: f64,
    /// From the cut's inner end, and from the wall's: how deep it lies under the outer face,
    pub depth: [f64; 2],
    /// how far it lies, along the tube stood on, behind the foot's outer edge,
    pub along: [f64; 2],
    /// and behind the line where the two outsides would meet.
    pub to_face: [f64; 2],
}

impl BranchToe {
    /// The place `at` between its neighbours on the edge; `out` and `cut` are the ways out of the outer face and of the face
    /// cut for the weld there.
    #[must_use]
    pub fn new([before, at, after]: [P3; 3], out: P3, cut: P3) -> Option<Self> {
        let along = unit(sub(after, before))?;
        let out = square_to(out, along)?;
        let up = unit(cross(along, out))?;
        // (the outer face runs away from the cut)
        let up = if dot(up, cut) > 0.0 {
            scaled(up, -1.0)
        } else {
            up
        };
        Some(Self { at, along, out, up })
    }

    /// The point `d` up the outer face.
    #[must_use]
    pub fn above(&self, d: f64) -> P3 {
        on_ray(self.at, self.up, d)
    }

    /// The way down the outer face, towards the other tube.
    #[must_use]
    pub fn down(&self) -> P3 {
        scaled(self.up, -1.0)
    }

    /// How deep `p` lies under the outer face.
    #[must_use]
    pub fn depth(&self, p: P3) -> f64 {
        dot(sub(self.at, p), self.out)
    }

    /// Two ways square to `way` and to each other.
    #[must_use]
    pub fn across(&self, way: P3) -> Option<[P3; 2]> {
        let one = unit(cross(way, self.along))?;
        Some([one, unit(cross(way, one))?])
    }

    /// Where the points `line` pass through this place's plane nearest to `from`, and how far off that is.
    #[must_use]
    pub fn crossing(&self, line: &[P3], from: P3) -> Option<(f64, P3)> {
        let off = |p: P3| dot(sub(p, self.at), self.along);
        let meets = line.windows(2).filter_map(|two| {
            let &[a, b] = two else { return None };
            let (u, v) = (off(a), off(b));
            if u * v > 0.0 || (u - v).abs() < 1e-12 {
                return None;
            }
            let p = add(a, scaled(sub(b, a), u / (u - v)));
            Some((length(sub(p, from)), p))
        });
        meets.min_by(|a, b| a.0.total_cmp(&b.0))
    }

    /// The foot here: the outer face runs on to `on` of the other tube, whose way out there is `chord`; the cut's inner end
    /// and the wall's are `ends`. `None` where the other tube does not face it.
    #[must_use]
    pub fn foot(&self, (on, chord): (P3, P3), ends: [P3; 2]) -> Option<BranchFoot> {
        let up = square_to(chord, self.along)?;
        // the quarter turn that takes the way out to the way up the outer face takes this one to the other tube's way out
        let turned = cross(self.along, self.out);
        let sense = if dot(turned, self.up) > 0.0 {
            -1.0
        } else {
            1.0
        };
        let x = scaled(cross(self.along, up), sense);
        let rise = dot(self.up, up);
        if rise <= 0.0 {
            return None;
        }
        let cut = sub(self.at, ends[0]);
        let ahead = |p: P3, q: P3| dot(sub(p, q), x);
        Some(BranchFoot {
            dihedral: rise.det_atan2(dot(self.up, x)),
            included: dot(cut, up).det_atan2(dot(cut, x)).max(0.0),
            depth: ends.map(|p| self.depth(p)),
            along: ends.map(|p| ahead(self.at, p)),
            to_face: ends.map(|p| ahead(on, p)),
        })
    }
}

impl BranchFoot {
    /// How far a wall `wall` thick reaches along the other tube's outside.
    #[must_use]
    pub fn slant(&self, wall: f64) -> f64 {
        wall / self.dihedral.det_sin()
    }

    /// How far out of a root open by `opening` the groove has grown `high`.
    #[must_use]
    pub fn grown(&self, high: f64, opening: f64) -> f64 {
        (high - opening).max(0.0) / self.included.det_tan()
    }
}

/// `v` without what of it runs along the unit `along`, made unit.
fn square_to(v: P3, along: P3) -> Option<P3> {
    unit(sub(v, scaled(along, dot(v, along))))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A wall 10 thick leaning over at 60 degrees, its inner corner on the plate, cut back at 40 degrees from there. By hand:
    /// that corner lies 10 / sin 60 = 11.547 behind the line where the outsides meet; the cut y = (x + 11.547) tan 40 meets
    /// the outer face y = x tan 60 at x = 9.6891 / 0.89295 = 10.8506, y = 18.7938. 3 high it is 3 / tan 40 = 3.5753 along.
    /// The same whichever way the edge runs.
    #[test]
    fn a_leaning_foot_is_read_h125() {
        let (sin, cos) = 60.0_f64.to_radians().det_sin_cos();
        let (at, root) = ([10.8506, 0.0, 18.7938], [-11.547, 0.0, 0.0]);
        let bevel = 40.0_f64.to_radians();
        for way in [1.0, -1.0] {
            let line = [[at[0], -way, at[2]], at, [at[0], way, at[2]]];
            let toe = BranchToe::new(
                line,
                [sin, 0.0, -cos],
                [bevel.det_sin(), 0.0, -bevel.det_cos()],
            )
            .unwrap();
            let foot = toe.foot(([0.0; 3], [0.0, 0.0, 1.0]), [root; 2]).unwrap();
            let read = [
                foot.dihedral.to_degrees(),
                foot.included.to_degrees(),
                foot.depth[0],
                foot.along[1],
                foot.to_face[1],
                foot.grown(3.0, 0.0),
            ];
            for (got, want) in read
                .into_iter()
                .zip([60.0, 40.0, 10.0, 22.3976, 11.547, 3.5753])
            {
                assert!((got - want).abs() < 1e-3, "{read:?}");
            }
            assert!((foot.slant(10.0) - 11.547).abs() < 1e-3);
            let (off, p) = toe
                .crossing(&[[0.0, -3.0, 0.0], [0.0, 5.0, 0.0]], [0.0, 0.0, 2.0])
                .unwrap();
            assert!((off - 2.0).abs() < 1e-9 && p[1].abs() < 1e-9);
        }
    }
}
