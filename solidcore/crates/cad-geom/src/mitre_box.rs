//! The box a mitre cuts away at a corner of a swept path ([`MitreBox`]).

use cad_values::Vec3;

use crate::det::DetMath as _;
use crate::vec_geom::Vec3Geom as _;

/// What a mitre cuts away: a box on one side of the mitre's plane, in the corner's frame at `at`.
#[derive(Clone, Copy, Debug)]
pub struct MitreBox {
    /// The corner.
    pub at: Vec3,
    /// Square to the mitre's plane, on the side cut away.
    pub n: Vec3,
    /// The corner's axis.
    pub u: Vec3,
    /// Square to both.
    pub v: Vec3,
    /// From where to where the box runs along `u` and along `v`.
    pub across: [(f64, f64); 2],
    /// How far it runs along `n` from the mitre's plane.
    pub depth: f64,
    /// How far back along the run the mitre reaches from the corner.
    pub back: f64,
}

impl MitreBox {
    /// The box on the `+cut_normal` side of the plane through `at` square to the unit `cut_normal`,
    /// fitted tightly in the corner's orthonormal frame `(cut_normal, axis, cut_normal × axis)`
    /// around the corner section swept along `dir` over both the forward `lead` and the inner-side
    /// crossing back to the mitre plane. `reach(from, d)` is how far the section reaches from a
    /// point along a direction. Sizing in the corner frame keeps an out-of-plane profile offset
    /// along `axis` from bloating the box across the path's plane (tangency-labs/solidcraft#13543,
    /// tangency-labs/solidcraft#23185). `adjacent_arc` is the segment at the corner where it is an
    /// arc: its centre, axis and angle.
    #[must_use]
    pub fn new(
        reach: impl Fn(Vec3, Vec3) -> f64,
        at: Vec3,
        dir: Vec3,
        cut_normal: Vec3,
        axis: Vec3,
        lead: f64,
        adjacent_arc: Option<(Vec3, Vec3, f64)>,
    ) -> MitreBox {
        let n = cut_normal;
        let u = axis;
        let v = n.cross(u);
        let cos_half = dir.dot(n).max(1e-6);
        let ahead = reach(at, n).max(0.0);
        let back = ahead / cos_half;

        let u_min = -reach(at, -u);
        let u_max = reach(at, u);
        let dv = dir.dot(v);
        let s_v_min = (-back * dv).min(lead * dv);
        let s_v_max = (-back * dv).max(lead * dv);
        let v_min = -reach(at, -v) + s_v_min;
        let v_max = reach(at, v) + s_v_max;
        let n_max = ahead + lead * cos_half;

        // When the adjacent segment is a circular arc, bound how far rotating the corner section
        // around the arc's axis over `back / radius` can move it in each cutter coordinate. For a
        // coplanar arc (`arc_axis ∥ u`), `u_perp` and `u × arc_axis` are both zero, so `arc_pad_u`
        // stays zero and straight/coplanar runs remain tightly bounded along `u`.
        let (arc_pad_u, arc_pad_v, arc_pad_n) = match adjacent_arc {
            Some((center, arc_axis, arc_angle)) if back > 0.0 => {
                let radius = at.dist(center);
                match arc_axis.normalized() {
                    Some(k) if radius > 0.0 => {
                        let theta = ((back / radius) * 1.1).min(arc_angle.abs());
                        let one_minus_cos = if theta >= std::f64::consts::PI {
                            2.0
                        } else {
                            1.0 - theta.det_cos()
                        };
                        let sin_bound = if theta >= std::f64::consts::FRAC_PI_2 {
                            1.0
                        } else {
                            theta.det_sin()
                        };
                        let arc_disp = |w: Vec3| -> f64 {
                            let w_perp = w - k * w.dot(k);
                            let w_cross = w.cross(k);
                            let r_w = if w_perp.len() > 1e-12 {
                                reach(center, w_perp)
                                    .abs()
                                    .max(reach(center, -w_perp).abs())
                            } else {
                                0.0
                            };
                            let c_w = if w_cross.len() > 1e-12 {
                                reach(at, w_cross).abs().max(reach(at, -w_cross).abs())
                            } else {
                                0.0
                            };
                            one_minus_cos * r_w + sin_bound * c_w
                        };
                        (arc_disp(u), arc_disp(v), arc_disp(n))
                    }
                    _ => (0.0, 0.0, 0.0),
                }
            }
            _ => (0.0, 0.0, 0.0),
        };
        let pad_u = 0.05 * (u_max - u_min).max(0.0) + arc_pad_u + 1e-3;
        let pad_v = 0.05 * (v_max - v_min).max(0.0) + 0.05 * (lead + back) + arc_pad_v + 1e-3;
        let pad_n = 0.05 * n_max.max(0.0) + arc_pad_n + 1e-3;

        let across = [
            (u_min - pad_u, u_max + pad_u),
            (v_min - pad_v, v_max + pad_v),
        ];
        MitreBox {
            at,
            n,
            u,
            v,
            across,
            depth: n_max + pad_n,
            back,
        }
    }

    /// How far `p` lies past the mitre's plane, on the side cut away.
    #[must_use]
    pub fn past(&self, p: Vec3) -> f64 {
        (p - self.at).dot(self.n)
    }

    /// Whether `p` lies in the box, or within `margin` of it in each of its directions.
    #[must_use]
    pub fn holds(&self, p: Vec3, margin: f64) -> bool {
        let d = p - self.at;
        let [along_u, along_v] = self.across;
        [
            (self.past(p), (0.0, self.depth)),
            (d.dot(self.u), along_u),
            (d.dot(self.v), along_v),
        ]
        .into_iter()
        .all(|(x, (from, to))| x >= from - margin && x <= to + margin)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A square corner from `-x` into `y`, and a section 2 wide inside it, 1 high: the mitre
    /// reaches 2 back along the run, and the box holds what the run carries past the mitre's
    /// plane there, but not the section 3 back or a point before the plane.
    #[test]
    fn the_box_holds_what_a_run_carries_past_the_mitre() {
        let at = Vec3::new(0.0, 0.0, 0.0);
        let dir = Vec3::new(-1.0, 0.0, 0.0);
        let half = 0.5_f64.sqrt();
        let normal = Vec3::new(-half, half, 0.0);
        let section =
            [[0.0, 0.0], [2.0, 0.0], [2.0, 1.0], [0.0, 1.0]].map(|[y, z]| Vec3::new(0.0, y, z));
        let reach = |from: Vec3, d: Vec3| {
            section
                .iter()
                .map(|p| (*p - from).dot(d))
                .fold(f64::MIN, f64::max)
        };
        let cut = MitreBox::new(reach, at, dir, normal, Vec3::new(0.0, 0.0, -1.0), 0.0, None);
        assert!((cut.back - 2.0).abs() < 1e-12, "{}", cut.back);
        assert!(cut.holds(Vec3::new(0.5, 1.5, 0.5), 0.0));
        assert!((cut.past(Vec3::new(0.5, 1.5, 0.5)) - half).abs() < 1e-12);
        assert!(!cut.holds(Vec3::new(1.5, 0.5, 0.5), 0.0));
        assert!(!cut.holds(Vec3::new(3.0, 4.0, 0.5), 0.0));
        assert!(cut.holds(Vec3::new(3.0, 4.0, 0.5), 2.0));
    }
}
