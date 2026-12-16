//! A chamfer's sizes as its definition keeps them (#2486): two distances, a distance and an
//! angle, or a chord, with the wedge angle they were converted at. A chamfer is the section
//! generator's order 0, the straight chord between the feet of a point that stands off the
//! two supports by the offsets `r_1`, `r_2` (the ball's offsets); the sizes say what those
//! offsets were asked as.
//!
//! In the plane square to the edge, the supports meet at the wedge angle `alpha` (the angle
//! between the two setback rays, `0 < alpha < pi`). A point at signed distance `r_1` off support
//! 1 and `r_2` off support 2 has its feet at the setbacks
//!
//! `d_1 = (r_2 + r_1 cos alpha) / sin alpha`, `d_2 = (r_1 + r_2 cos alpha) / sin alpha`
//!
//! from the edge, along supports 1 and 2, so `r_1 = (d_2 - d_1 cos alpha) / sin alpha` and
//! `r_2 = (d_1 - d_2 cos alpha) / sin alpha`. Positive offsets point into the wedge.
//! The normals at two valid feet can meet outside an acute wedge. The chord still joins
//! the two setback rays inside the wedge. A distance `d` along support 1 and
//! the chamfer's angle `theta` to it set `d_2 = d sin theta / sin(alpha + theta)` (the
//! triangle of the edge and the two feet), `alpha + theta < pi`; a chord `c` has equal
//! setbacks `d = c / (2 sin(alpha / 2))`.
//!
//! Between planes `alpha` is the planes' angle, and the sizes hold all along the edge.
//! Elsewhere they hold where the wedge was measured: the offsets, not the setbacks, are
//! what the definition keeps along the edge. Edges of one size on a tangent chain are one
//! chamfer, so one pair of offsets, and their rails meet where the edges run on into each
//! other: its wedge is that of its edges between planes, on which the sizes then hold all
//! along. Without one it is the narrowest of its edges' wedges, whose offsets are the
//! smallest. On a closed chain each edge's wedge is taken where it is narrowest along the
//! edge, found by the same enclosures (`blend::chamfer_side::narrowest_wedge_station`, to
//! within its search's gap; the middle where the faces cannot be enclosed), not at its
//! middle, which its vertices place, and a closed face's seam places those (#25530): a
//! setback is then nowhere much past its size. An open chain's edges are still measured at
//! their middles, as before #25530 (its narrowest is a separate change), so a setback can
//! run well past its size where the wedge narrows (about 4 times on the tangent bore of
//! `fillets/14283-chamfer-tangent-bore-edges`). Unequal sizes can fold at it, so it
//! moves up to the least wedge at which the smallest setback keeps a thousand edge tolerances
//! at the chain's widest wedge, bounded from above by enclosures of the faces' normals along
//! each edge (`blend::chamfer_side::widest_wedge_bound`), not by samples. The sizes drift. A rim whose wedge runs from 63.4 to
//! 116.6 degrees, asked 1 and 2, is measured at 86.4 and has setbacks from 0.01 to 1.95 and
//! from 1.73 to 2.61. Setbacks that hold at every station are another definition, a record
//! kind not built yet (`record::ChamferKindRecord::Setbacks`, its station in
//! `blend::fillet_section::setback_station`). Edges between planes of different wedges have
//! no one pair. A chain of equal setbacks uses the local wedge on the intervening curved
//! supports: if the signed unit normals at the feet have dot product q, the common offset is
//! d sqrt((1 + q) / (1 - q)).
//!
//! Not upstream (solidcore's, #2486). Deviations: none. No recursion.

use crate::error::{Result, SolidError};
use crate::math::det;
use crate::math::PI;

const OP: &str = "surface::procedural_blend::chamfer";

/// How a chamfer's size was asked for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ChamferSize {
    /// The setbacks from the edge along supports 1 and 2 (equal distances: the same twice).
    Distances([f64; 2]),
    /// The setback from the edge along support 1, and the angle (radians) between the
    /// chamfer and support 1.
    DistanceAngle {
        /// The setback along support 1.
        distance: f64,
        /// The chamfer's angle to support 1, `0 < angle < pi - wedge`.
        angle: f64,
    },
    /// The chord between the rails (equal setbacks; `SmApiChamferFillet`'s distance).
    Chord(f64),
}

impl ChamferSize {
    /// The larger of the two setbacks these sizes give at a right wedge (module docs:
    /// `d_2 = d tan theta` for a distance and an angle, `c / sqrt 2` for a chord): how far the
    /// chamfer reaches from its edge where the supports meet square. An angle the right wedge
    /// does not take (`theta >= pi / 2`) reaches its distance.
    pub fn right_wedge_reach(&self) -> f64 {
        match *self {
            Self::Distances([a, b]) => a.max(b),
            Self::DistanceAngle { distance, angle } if angle < PI / 2.0 => {
                distance.max(distance * det::tan(angle))
            }
            Self::DistanceAngle { distance, .. } => distance,
            Self::Chord(c) => c / std::f64::consts::SQRT_2,
        }
    }
}

/// A chamfer's sizes and the wedge angle they were converted to offsets at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChamferDefinition {
    /// The sizes as asked.
    pub size: ChamferSize,
    /// The angle between the supports at the edge, inside the wedge the chamfer cuts
    /// across, `0 < wedge < pi`.
    pub wedge: f64,
    /// The two offsets follow the local wedge to preserve an equal setback on the supports.
    stationwise: bool,
    /// Not the fork's: where the supports turn tangent the rolling radius of an equal setback
    /// grows without bound; this one stops growing near there, and the setbacks run out to
    /// zero at the tangency instead.
    runs_out: bool,
}

fn positive(x: f64) -> bool {
    x.is_finite() && x > 0.0
}

impl ChamferDefinition {
    /// Not upstream (#20158): writes every field of this chamfer definition into `d`.
    pub(crate) fn content(&self, d: &mut crate::geom::content::Digest) {
        let Self {
            size,
            wedge,
            stationwise,
            runs_out,
        } = self;
        match size {
            ChamferSize::Distances([a, b]) => {
                d.tag(1);
                d.f64(*a);
                d.f64(*b);
            }
            ChamferSize::DistanceAngle { distance, angle } => {
                d.tag(2);
                d.f64(*distance);
                d.f64(*angle);
            }
            ChamferSize::Chord(c) => {
                d.tag(3);
                d.f64(*c);
            }
        }
        d.f64(*wedge);
        d.bool(*stationwise);
        // only when set, so every other chamfer keeps its digest
        if *runs_out {
            d.tag(4);
        }
    }

    /// The sizes at the wedge `wedge`, checked: every size finite and positive, the wedge
    /// and the angle inside their ranges.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a size that is not finite and positive, a wedge outside
    /// `(0, pi)`, or an angle outside `(0, pi - wedge)`.
    pub fn new(size: ChamferSize, wedge: f64) -> Result<Self> {
        let definition = Self {
            size,
            wedge,
            stationwise: false,
            runs_out: false,
        };
        definition.validate()?;
        Ok(definition)
    }

    /// Check the public size and wedge against the kind of chamfer being stored.
    pub(super) fn validate(&self) -> Result<()> {
        let wedge = self.wedge;
        if !(wedge.is_finite() && wedge > 0.0 && wedge < PI) {
            return Err(SolidError::invalid_input(
                OP,
                "a chamfer's wedge angle is between 0 and pi",
            ));
        }
        let sizes_ok = match self.size {
            ChamferSize::Distances([a, b]) => positive(a) && positive(b),
            ChamferSize::DistanceAngle { distance, angle } => {
                positive(distance) && positive(angle) && angle + wedge < PI
            }
            ChamferSize::Chord(c) => positive(c),
        };
        if !sizes_ok {
            return Err(SolidError::invalid_input(
                OP,
                "a chamfer's sizes are finite and positive, its angle less than pi less the wedge's",
            ));
        }
        if self.stationwise && !matches!(self.size, ChamferSize::Distances([a, b]) if a == b) {
            return Err(SolidError::invalid_input(
                OP,
                "a local wedge needs equal positive setbacks",
            ));
        }
        if self.runs_out && !self.stationwise {
            return Err(SolidError::invalid_input(
                OP,
                "only a setback held at every station runs out",
            ));
        }
        Ok(())
    }

    /// Hold the same setback in the tangent planes at every pair of support feet.
    /// The stored wedge describes the reference section for reporting the sizes.
    pub fn at_every_station(mut self) -> Result<Self> {
        self.stationwise = true;
        self.validate()?;
        Ok(self)
    }

    /// Not the fork's: a setback held at every station that runs out to zero where the
    /// supports turn tangent (module docs of `blend::fillet_standard_solver::p1`'s
    /// `runout_setback_radius`), rather than failing there.
    ///
    /// # Errors
    ///
    /// `InvalidInput` unless the setback is held at every station ([`Self::at_every_station`]).
    pub fn running_out(mut self) -> Result<Self> {
        self.runs_out = true;
        self.validate()?;
        Ok(self)
    }

    /// Whether the setback runs out where the supports turn tangent ([`Self::running_out`]).
    #[must_use]
    pub fn runs_out(self) -> bool {
        self.runs_out
    }

    /// The setback that fixes the rolling radius at each station, if specified.
    #[must_use]
    pub fn constant_setback(self) -> Option<f64> {
        match self.size {
            ChamferSize::Distances([d, _]) if self.stationwise => Some(d),
            _ => None,
        }
    }

    /// The sizes of the chamfer of `offsets` at `wedge`: its two setbacks.
    ///
    /// # Errors
    ///
    /// Those of [`Self::new`] (an offset that is not positive gives a setback that may
    /// not be).
    pub fn of_offsets(offsets: [f64; 2], wedge: f64) -> Result<Self> {
        let [r1, r2] = offsets;
        let (s, c) = det::sin_cos(wedge);
        Self::new(
            ChamferSize::Distances([(r2 + r1 * c) / s, (r1 + r2 * c) / s]),
            wedge,
        )
    }

    /// The setbacks from the edge along supports 1 and 2.
    #[must_use]
    pub fn setbacks(&self) -> [f64; 2] {
        match self.size {
            ChamferSize::Distances(d) => d,
            ChamferSize::DistanceAngle { distance, angle } => [
                distance,
                distance * det::sin(angle) / det::sin(self.wedge + angle),
            ],
            ChamferSize::Chord(c) => {
                let d = c / (2.0 * det::sin(0.5 * self.wedge));
                [d, d]
            }
        }
    }

    /// The signed normal offsets to the intersection of the normals at the two feet.
    /// Each offset is positive towards the other support's setback ray.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for invalid sizes or a wedge outside `(0, pi)`, a computed setback
    /// that underflows to zero, or a conversion that overflows.
    pub fn offsets(&self) -> Result<[f64; 2]> {
        self.validate()?;
        let [d1, d2] = self.setbacks();
        let (s, c) = det::sin_cos(self.wedge);
        let r = [(d2 - d1 * c) / s, (d1 - d2 * c) / s];
        if !(positive(d1) && positive(d2) && r[0].is_finite() && r[1].is_finite()) {
            return Err(SolidError::invalid_input(
                OP,
                "the chamfer needs finite offsets and positive finite setbacks",
            ));
        }
        Ok(r)
    }

    /// Whether the two radius lengths match this chamfer at its reference wedge.
    /// The tracer carries the direction towards the centre separately from its radius lengths.
    #[must_use]
    pub fn holds(&self, lengths: [f64; 2]) -> bool {
        let Ok(r) = self.offsets() else {
            return false;
        };
        lengths.iter().all(|&b| b >= 0.0) && self.matches_offsets(r.map(f64::abs), lengths)
    }

    /// Retain the radius lengths the tracer actually used and sign them in the reference wedge.
    pub(crate) fn signed_lengths(&self, lengths: [f64; 2]) -> Result<[f64; 2]> {
        let [a, b] = self.offsets()?;
        Ok([lengths[0].copysign(a), lengths[1].copysign(b)])
    }

    /// A stored constant-offset chord records which side of each setback ray the centre was on.
    pub(crate) fn holds_signed(&self, offsets: [f64; 2]) -> bool {
        let Ok(reference) = self.offsets() else {
            return false;
        };
        reference
            .iter()
            .zip(offsets)
            .all(|(&a, b)| a.signum() == b.signum() || (a == 0.0 && b == 0.0))
            && self.matches_offsets(reference, offsets)
    }

    pub(super) fn matches_offsets(&self, reference: [f64; 2], measured: [f64; 2]) -> bool {
        let [d1, d2] = self.setbacks();
        // The conversion rounds several operations on the setbacks, then divides by sin(wedge).
        let room = (64.0 * f64::EPSILON * d1 + 64.0 * f64::EPSILON * d2) / det::sin(self.wedge);
        reference
            .iter()
            .zip(measured)
            .all(|(&a, b)| b.is_finite() && (a - b).abs() <= room)
    }

    /// The chamfer scaled by `factor` (a uniform scale): its lengths scale, its angles
    /// stay.
    #[must_use]
    pub fn scaled(&self, factor: f64) -> Self {
        let size = match self.size {
            ChamferSize::Distances([a, b]) => ChamferSize::Distances([a * factor, b * factor]),
            ChamferSize::DistanceAngle { distance, angle } => ChamferSize::DistanceAngle {
                distance: distance * factor,
                angle,
            },
            ChamferSize::Chord(c) => ChamferSize::Chord(c * factor),
        };
        Self {
            size,
            wedge: self.wedge,
            stationwise: self.stationwise,
            runs_out: self.runs_out,
        }
    }
}

/// A running-out setback's station ([`ChamferDefinition::running_out`]) as three equations in
/// the chord's ends and the supports' inward unit normals there, and its rolling curvature
/// `k = 1 / r`, each with its gradient with respect to `F`, `G`, `n_F`, `n_G` (in that order),
/// for a caller to chain with its own feet's and normals' partials.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RunoutStation {
    /// The equations' values, zero at a station.
    pub residual: [f64; 3],
    /// Each equation's gradient.
    pub gradient: [[crate::math::Vec3; 4]; 3],
    /// The rolling curvature, 0 where the supports are tangent.
    pub curvature: f64,
    /// Its gradient.
    pub curvature_gradient: [crate::math::Vec3; 4],
}

/// Not the fork's: the equations of a running-out setback `d` at the chord `F`, `G` between
/// inward unit normals `n_F`, `n_G` (`D = F - G`, `q = n_F . n_G`), written without the
/// rolling radius, which runs to infinity where the supports turn tangent:
///
/// - `D . w / |w|`, `w = n_F x n_G`: the normals' lines are coplanar;
/// - `D . (n_F + n_G)`: the chord is square to their bisector (they meet equally far off);
/// - `(D . D - 2 d^2 (1 + q)) / (2 d)`: the chord of the setback, `|D| = 2 d cos(theta / 2)`
///   with `theta` the normals' angle (no root, no cap).
///
/// Together they are the ball `F + r n_F = G + r n_G` with `r = d sqrt((1 + q) / (1 - q))`,
/// and the curvature is `k = (n_G - n_F) . D / (D . D) = 1 / r`. Where the normals are
/// parallel the first is taken along `along` (a unit tangent the caller marches on), the
/// limit of `w / |w|` for normals that part across the chord.
/// shortcut: below |w| = 1e-12 the first equation's normal-gradient is dropped, so Newton
/// there sees only its F, G terms; upgrade to the limit direction's derivative if a station
/// sits at exact tangency and fails to converge.
///
/// # Errors
///
/// `InvalidInput` for a setback that is not finite and positive, or a chord of no length.
pub fn runout_station(
    f: crate::math::Point3,
    g: crate::math::Point3,
    n_f: crate::math::Vec3,
    n_g: crate::math::Vec3,
    setback: f64,
    along: crate::math::Vec3,
) -> Result<RunoutStation> {
    use crate::math::Vec3;
    if !positive(setback) {
        return Err(SolidError::invalid_input(
            OP,
            "a running-out setback is finite and positive",
        ));
    }
    let d = f - g;
    let dd = d.length_squared();
    if !(dd.is_finite() && dd > 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "a running-out station's chord has a length",
        ));
    }
    // the coplanarity, along the normals' common perpendicular
    let w = n_f.cross(n_g);
    let s = w.length();
    let (w_hat, grad_nf0, grad_ng0) = if s > 1.0e-12 {
        let w_hat = w * (1.0 / s);
        let pd = (d - w_hat * d.dot(w_hat)) * (1.0 / s);
        (w_hat, n_g.cross(pd), pd.cross(n_f))
    } else {
        (along.unitize()?, Vec3::ZERO, Vec3::ZERO)
    };
    let sum = n_f + n_g;
    let s2 = setback * setback;
    let residual = [
        d.dot(w_hat),
        d.dot(sum),
        (dd - 2.0 * s2 * (1.0 + n_f.dot(n_g))) / (2.0 * setback),
    ];
    let gradient = [
        [w_hat, w_hat * -1.0, grad_nf0, grad_ng0],
        [sum, sum * -1.0, d, d],
        [
            d * (1.0 / setback),
            d * (-1.0 / setback),
            n_g * -setback,
            n_f * -setback,
        ],
    ];
    let part = n_g - n_f;
    let curvature = part.dot(d) / dd;
    let df = (part - d * (2.0 * curvature)) * (1.0 / dd);
    let curvature_gradient = [df, df * -1.0, d * (-1.0 / dd), d * (1.0 / dd)];
    Ok(RunoutStation {
        residual,
        gradient,
        curvature,
        curvature_gradient,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() <= 1e-14 * (1.0 + b.abs())
    }

    #[test]
    fn a_right_angle_s_offsets_are_the_other_setbacks() {
        let c = ChamferDefinition::new(ChamferSize::Distances([1.0, 2.0]), 0.5 * PI).unwrap();
        let [r1, r2] = c.offsets().unwrap();
        assert!(close(r1, 2.0) && close(r2, 1.0), "{r1} {r2}");
        let back = ChamferDefinition::of_offsets([r1, r2], 0.5 * PI).unwrap();
        let [d1, d2] = back.setbacks();
        assert!(close(d1, 1.0) && close(d2, 2.0), "{d1} {d2}");
        assert!(c.holds([r1, r2]));
    }

    /// Not the fork's: only a setback held at every station runs out, and scaling keeps it.
    #[test]
    fn only_a_stationwise_setback_runs_out() {
        let c = ChamferDefinition::new(ChamferSize::Distances([1.0, 1.0]), 0.5 * PI).unwrap();
        assert!(c.running_out().is_err());
        let held = c.at_every_station().unwrap();
        assert!(!held.runs_out());
        assert!(held.running_out().unwrap().scaled(2.0).runs_out());
    }

    #[test]
    fn a_chord_s_setbacks_and_offsets() {
        // a chord of 1 on a square edge: setbacks 1/sqrt 2, offsets 1/sqrt 2
        let c = ChamferDefinition::new(ChamferSize::Chord(1.0), 0.5 * PI).unwrap();
        let h = std::f64::consts::FRAC_1_SQRT_2;
        let [d1, d2] = c.setbacks();
        let [r1, r2] = c.offsets().unwrap();
        assert!(close(d1, h) && close(d2, h) && close(r1, h) && close(r2, h));
    }

    #[test]
    fn a_distance_and_angle_on_a_square_edge() {
        // 45 degrees on a square edge: the second setback is the first
        let c = ChamferDefinition::new(
            ChamferSize::DistanceAngle {
                distance: 2.0,
                angle: 0.25 * PI,
            },
            0.5 * PI,
        )
        .unwrap();
        let [d1, d2] = c.setbacks();
        assert!(close(d1, 2.0) && close(d2, 2.0), "{d1} {d2}");
        // 30 degrees: tan 30 times the first
        let c = ChamferDefinition::new(
            ChamferSize::DistanceAngle {
                distance: 3.0,
                angle: PI / 6.0,
            },
            0.5 * PI,
        )
        .unwrap();
        assert!(close(c.setbacks()[1], 3.0 * det::tan(PI / 6.0)));
    }

    #[test]
    fn the_normals_at_valid_chamfer_feet_can_meet_outside_an_acute_wedge() {
        let wedge = 35_f64.to_radians();
        let (s, c) = det::sin_cos(wedge);
        for size in [
            ChamferSize::Distances([0.5, 0.2]),
            ChamferSize::Distances([0.2, 0.5]),
            ChamferSize::Distances([0.5, 0.5 * c]),
            ChamferSize::DistanceAngle {
                distance: 0.5,
                angle: 15_f64.to_radians(),
            },
        ] {
            let chamfer = ChamferDefinition::new(size, wedge).unwrap();
            let [d1, d2] = chamfer.setbacks();
            let offsets @ [r1, r2] = chamfer.offsets().unwrap();
            // The feet are (d1 cos w, d1 sin w) and (d2, 0) in the section.
            // Adding each face's signed inward normal must reach the same point.
            assert!(close(d1 * c + r1 * s, d2));
            assert!(close(d1 * s - r1 * c, r2));
            assert!(r1 <= 0.0 || r2 <= 0.0);
            assert!(chamfer.holds(offsets.map(f64::abs)));
            assert!(!chamfer.holds([r1.abs(), -1.0]));
            let [back1, back2] = ChamferDefinition::of_offsets(offsets, wedge)
                .unwrap()
                .setbacks();
            assert!(close(back1, d1) && close(back2, d2));
        }
    }

    #[test]
    fn an_offset_changes_sign_when_the_normal_intersection_crosses_a_face() {
        // In a 60-degree wedge with d1 = 2 the centre crosses support 1 at d2 = 1.
        for (d2, side) in [(0.9, -1.0), (1.1, 1.0)] {
            let chamfer =
                ChamferDefinition::new(ChamferSize::Distances([2.0, d2]), PI / 3.0).unwrap();
            let [r1, r2] = chamfer.offsets().unwrap();
            assert_eq!(r1.signum(), side);
            assert!(r2 > 0.0);
        }
    }

    #[test]
    fn hostile_sizes_are_refused() {
        for (size, wedge) in [
            (ChamferSize::Distances([f64::NAN, 1.0]), 1.0),
            (ChamferSize::Distances([1.0, -1.0]), 1.0),
            (ChamferSize::Chord(0.0), 1.0),
            (ChamferSize::Chord(1.0), PI),
            (ChamferSize::Chord(1.0), f64::INFINITY),
            (
                ChamferSize::DistanceAngle {
                    distance: 1.0,
                    angle: 2.0,
                },
                2.0,
            ),
        ] {
            assert!(ChamferDefinition::new(size, wedge).is_err(), "{size:?}");
        }
        let mut chamfer =
            ChamferDefinition::new(ChamferSize::Distances([1.0, 1.0]), PI / 2.0).unwrap();
        chamfer.wedge = -chamfer.wedge;
        assert!(chamfer.offsets().is_err());
    }

    use crate::math::Vec3;

    /// The feet of a ball of radius `r` at the origin whose inward normals part by `theta`
    /// in the x-z plane, and the setback that ball rolls for.
    fn runout_ball(r: f64, theta: f64) -> (Vec3, Vec3, Vec3, Vec3, f64) {
        let (s, c) = det::sin_cos(0.5 * theta);
        let (n_f, n_g) = (Vec3::new(s, 0.0, c), Vec3::new(-s, 0.0, c));
        (n_f * -r, n_g * -r, n_f, n_g, r * det::tan(0.5 * theta))
    }

    #[test]
    fn a_running_out_station_holds_on_its_ball_and_gives_its_curvature() {
        for (r, theta) in [(1.0, 0.5 * PI), (11.43, 0.2), (243.0, 0.02)] {
            let (f, g, n_f, n_g, d) = runout_ball(r, theta);
            let st = runout_station(f, g, n_f, n_g, d, Vec3::Y).unwrap();
            for e in st.residual {
                assert!(e.abs() <= 1e-12 * r, "{r} {theta}: {:?}", st.residual);
            }
            assert!(
                (st.curvature - 1.0 / r).abs() <= 1e-12 / r,
                "{r}: {}",
                st.curvature
            );
        }
    }

    #[test]
    fn a_running_out_station_ends_flush_where_the_supports_turn_tangent() {
        // the chord of 2 d in the common tangent plane, square to the march
        let d = 4.0;
        let (f, g) = (Vec3::new(d, 0.0, 0.0), Vec3::new(-d, 0.0, 0.0));
        let st = runout_station(f, g, Vec3::Z, Vec3::Z, d, Vec3::Y).unwrap();
        assert_eq!(st.residual, [0.0; 3]);
        assert_eq!(st.curvature, 0.0);
        assert!(st.gradient.iter().flatten().all(|v| v.length().is_finite()));
        // and the setback's chord is no longer free: a longer one is off
        let st = runout_station(f * 1.1, g, Vec3::Z, Vec3::Z, d, Vec3::Y).unwrap();
        assert!(st.residual[2] > 0.0, "{:?}", st.residual);
    }

    #[test]
    fn a_running_out_station_s_gradients_are_its_differences() {
        let v = [
            Vec3::new(1.3, -0.2, 0.4),
            Vec3::new(-0.9, 0.3, 0.1),
            Vec3::new(0.3, 0.1, 0.95),
            Vec3::new(-0.4, 0.2, 0.9),
        ];
        let at = |v: [Vec3; 4]| runout_station(v[0], v[1], v[2], v[3], 0.7, Vec3::Y).unwrap();
        let st = at(v);
        let h = 1e-6;
        for (i, axis) in (0..4).flat_map(|i| [Vec3::X, Vec3::Y, Vec3::Z].map(|a| (i, a))) {
            let (mut up, mut down) = (v, v);
            up[i] += axis * h;
            down[i] -= axis * h;
            let (a, b) = (at(up), at(down));
            for e in 0..3 {
                let fd = (a.residual[e] - b.residual[e]) / (2.0 * h);
                let an = st.gradient[e][i].dot(axis);
                assert!(
                    (fd - an).abs() <= 1e-6 * (1.0 + an.abs()),
                    "eq {e} arg {i}: {fd} {an}"
                );
            }
            let fd = (a.curvature - b.curvature) / (2.0 * h);
            let an = st.curvature_gradient[i].dot(axis);
            assert!(
                (fd - an).abs() <= 1e-6 * (1.0 + an.abs()),
                "k arg {i}: {fd} {an}"
            );
        }
    }

    #[test]
    fn a_running_out_station_needs_a_setback_and_a_chord() {
        let p = Vec3::new(1.0, 0.0, 0.0);
        assert!(runout_station(p, p * -1.0, Vec3::Z, Vec3::Z, 0.0, Vec3::Y).is_err());
        assert!(runout_station(p, p, Vec3::Z, Vec3::Z, 1.0, Vec3::Y).is_err());
    }
}
