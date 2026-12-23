//! An analytic periodic V profile on a circle, without body or topology types.

use std::f64::consts::TAU;

use cad_values::{Loop2, Region2, Seg2, Vec2};

use crate::det::DetMath;

pub mod patch;

/// Why an axial band does not fit on the original cylinder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AxialRefusal {
    /// An input is invalid or the requested band extends beyond the cylinder.
    Range,
    /// Snapping the endpoints leaves no usable band.
    Collapsed,
}

/// Convert the requested offset and length to ordered stations on the cylinder.
/// Endpoints within the modeling tolerance snap to the two rims.
/// The stock height and modeling tolerance come from the kernel and must be finite and positive.
pub fn axial_band(
    height: f64,
    offset: f64,
    length: f64,
    reverse: bool,
    tolerance: f64,
) -> Result<[f64; 2], AxialRefusal> {
    let end = offset + length;
    if ![offset, length, end].into_iter().all(f64::is_finite)
        || offset < 0.0
        || length <= tolerance
        || end > height + tolerance
    {
        return Err(AxialRefusal::Range);
    }
    let snap = |z: f64| {
        if z <= tolerance {
            0.0
        } else if z >= height - tolerance {
            height
        } else {
            z
        }
    };
    // Snap in the request's direction before reflecting the stations. In
    // particular, an accepted rounded height + tolerance cannot escape the stock.
    let [lo, hi] = [snap(offset), snap(end)];
    let [lo, hi] = if reverse {
        [height - hi, height - lo]
    } else {
        [lo, hi]
    };
    if hi - lo <= tolerance {
        return Err(AxialRefusal::Collapsed);
    }
    Ok([lo, hi])
}

/// Why an analytic groove pattern could not be constructed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// A dimension or angle is outside the usable numeric range.
    InvalidSize,
    /// Rounding the requested pitch yields an unsupported number of grooves.
    Count {
        /// Largest count accepted by the caller.
        limit: u32,
    },
    /// The groove reaches the axis or its tolerance zone.
    Wall,
    /// A groove or the land between grooves is too narrow to resolve.
    Land,
}

/// A periodic series of symmetric V grooves at a fixed outer radius.
#[derive(Clone, Copy, Debug)]
pub struct Profile {
    count: u32,
    radius: f64,
    root: f64,
    half_angle: f64,
    mouth: f64,
    step: f64,
    tolerance: f64,
}

/// Transverse geometry for one groove, in increasing angular order.
#[derive(Clone, Copy, Debug)]
pub struct Groove {
    /// Angle in radians at the first side of the mouth.
    pub left: f64,
    /// Angle in radians at the second side of the mouth.
    pub right: f64,
    /// Angle in radians where the following groove begins, unwrapped.
    pub next_left: f64,
    /// Root point in the transverse plane.
    pub root: Vec2,
}

impl Profile {
    /// Fit a whole number of grooves to the original circumference.
    /// The caller supplies the modeling tolerance and construction limit.
    pub fn new(
        radius: f64,
        pitch: f64,
        depth: f64,
        angle_deg: f64,
        tolerance: f64,
        limit: u32,
    ) -> Result<Self, Refusal> {
        if ![radius, pitch, depth, angle_deg, tolerance]
            .into_iter()
            .all(f64::is_finite)
            || tolerance <= 0.0
            || pitch <= 0.0
            || depth <= tolerance
            || !(0.0 < angle_deg && angle_deg < 180.0)
        {
            return Err(Refusal::InvalidSize);
        }
        let root = radius - depth;
        if root <= tolerance {
            return Err(Refusal::Wall);
        }
        let count = (TAU * radius / pitch).round();
        if !(2.0..=f64::from(limit)).contains(&count) {
            return Err(Refusal::Count { limit });
        }
        let step = TAU / count;
        let half_angle = angle_deg.to_radians() / 2.0;
        let mouth = half_angle - (root / radius * half_angle.det_sin()).det_asin();
        let profile = Self {
            count: count as u32,
            radius,
            root,
            half_angle,
            mouth,
            step,
            tolerance,
        };
        profile.check_mouth(mouth)?;
        Ok(profile)
    }

    /// Number of grooves after rounding, with positive half ties rounded up.
    pub fn count(self) -> u32 {
        self.count
    }
    /// Angular spacing of successive grooves, in radians.
    pub fn step(self) -> f64 {
        self.step
    }
    /// Minimum radius at the bottom of a groove.
    pub fn root(self) -> f64 {
        self.root
    }
    /// Circumferential distance between grooves at the original radius.
    pub fn effective_pitch(self) -> f64 {
        self.radius * self.step
    }
    /// Angular half-width of a groove at the original radius, in radians.
    pub fn mouth(self) -> f64 {
        self.mouth
    }

    /// Total transverse area removed by all grooves.
    pub fn removed_area(self) -> f64 {
        f64::from(self.count)
            * (self.radius * self.radius * self.mouth
                - self.root * self.radius * self.mouth.det_sin())
    }

    /// Expected volume removed along the band and the tolerance on that volume.
    pub fn removal_volume(self, [lo, hi]: [f64; 2]) -> (f64, f64) {
        let expected = self.removed_area() * (hi - lo);
        let bound =
            (self.tolerance * self.radius * (hi - lo + self.radius) * TAU).min(expected * 0.01);
        (expected, bound)
    }

    /// Cutter radius outside the stock's tolerance zone, and its proven mouth half-width.
    pub fn cutter_envelope(self) -> Result<(f64, f64), Refusal> {
        let radius = self.radius + 2.0 * self.tolerance;
        self.cutter_mouth(radius).map(|mouth| (radius, mouth))
    }

    /// Complete transverse solid profile with analytic lands and groove flanks.
    /// Each sector emits the first flank, second flank, and cylindrical land in order.
    pub fn transverse_profile(self) -> Region2 {
        let radius = self.radius;
        let mut segs = Vec::new();
        for g in self.grooves() {
            segs.extend([
                Seg2::Line {
                    a: polar(radius, g.left),
                    b: g.root,
                },
                Seg2::Line {
                    a: g.root,
                    b: polar(radius, g.right),
                },
                Seg2::Arc {
                    center: Vec2::ZERO,
                    radius,
                    start: g.right,
                    sweep: g.next_left - g.right,
                },
            ]);
        }
        Region2 {
            outer: Loop2 { segs },
            holes: Vec::new(),
        }
    }

    fn check_mouth(self, mouth: f64) -> Result<(), Refusal> {
        // Every point of the groove is inside its two end rays and at least at
        // the root radius. The chord at that radius bounds the separation.
        if mouth * self.radius > self.tolerance
            && mouth < self.step / 2.0
            && 2.0 * self.root * (self.step / 2.0 - mouth).det_sin() > self.tolerance
        {
            Ok(())
        } else {
            Err(Refusal::Land)
        }
    }

    /// Half-width in radians where the same flanks meet a larger cutter
    /// radius. Checks that cutters at this radius remain disjoint.
    pub fn cutter_mouth(self, radius: f64) -> Result<f64, Refusal> {
        if !radius.is_finite() || radius <= self.radius {
            return Err(Refusal::InvalidSize);
        }
        let mouth = self.half_angle - (self.root / radius * self.half_angle.det_sin()).det_asin();
        self.check_mouth(mouth)?;
        Ok(mouth)
    }

    /// Generate each groove once, beginning at the groove centred on angle zero.
    pub fn grooves(self) -> impl Iterator<Item = Groove> {
        (0..self.count).map(move |i| {
            let center = self.step * f64::from(i);
            Groove {
                left: center - self.mouth,
                right: center + self.mouth,
                next_left: self.step * f64::from(i + 1) - self.mouth,
                root: polar(self.root, center),
            }
        })
    }

    /// Closed transverse profile of a cutter for one groove. Pass the
    /// half-width returned by [`Self::cutter_mouth`] for this radius.
    pub fn cutter(self, index: u32, radius: f64, mouth: f64) -> Region2 {
        let center = self.step * f64::from(index);
        let root = polar(self.root, center);
        Region2 {
            outer: Loop2 {
                segs: vec![
                    Seg2::Line {
                        a: root,
                        b: polar(radius, center - mouth),
                    },
                    Seg2::Arc {
                        center: Vec2::ZERO,
                        radius,
                        start: center - mouth,
                        sweep: 2.0 * mouth,
                    },
                    Seg2::Line {
                        a: polar(radius, center + mouth),
                        b: root,
                    },
                ],
            },
            holes: Vec::new(),
        }
    }
}

/// Cartesian coordinates of a transverse polar point with an angle in radians.
pub fn polar(radius: f64, angle: f64) -> Vec2 {
    let (sin, cos) = angle.det_sin_cos();
    Vec2::new(radius * cos, radius * sin)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn axial_band_keeps_tolerance_limit_inside_the_stock() {
        let tolerance = 1e-5;
        let end = 1.0 + tolerance;
        for reverse in [false, true] {
            assert_eq!(
                axial_band(1.0, 0.0, end, reverse, tolerance),
                Ok([0.0, 1.0])
            );
            assert_eq!(
                axial_band(1.0, 0.0, end.next_up(), reverse, tolerance),
                Err(AxialRefusal::Range)
            );
        }
    }

    #[test]
    fn axial_band_reverses_and_snaps_without_changing_a_valid_interior_band() {
        let tol = 1e-5;
        assert_eq!(axial_band(20.0, 3.0, 10.0, false, tol), Ok([3.0, 13.0]));
        assert_eq!(axial_band(20.0, 3.0, 10.0, true, tol), Ok([7.0, 17.0]));
        assert_eq!(
            axial_band(20.0, tol / 2.0, 20.0, false, tol),
            Ok([0.0, 20.0])
        );
        assert_eq!(
            axial_band(20.0, 3.0, 18.0, true, tol),
            Err(AxialRefusal::Range)
        );
    }

    #[test]
    fn transverse_profile_keeps_the_sector_order() {
        let p = Profile::new(10.0, TAU * 10.0 / 3.0, 0.3, 90.0, 1e-5, 500).unwrap();
        let region = p.transverse_profile();
        assert!(region.holes.is_empty());
        assert_eq!(region.outer.segs.len(), 9);
        let land_sweep = TAU / 3.0 - 2.0 * p.mouth();
        for sector in region.outer.segs.as_chunks::<3>().0 {
            let [
                Seg2::Line { b, .. },
                Seg2::Line { a, .. },
                Seg2::Arc { radius, sweep, .. },
            ] = sector
            else {
                panic!("sector must have two flanks followed by its land");
            };
            assert_eq!(b, a);
            assert_eq!(*radius, 10.0);
            assert!((*sweep - land_sweep).abs() < 1e-12);
        }
    }

    #[test]
    fn analytic_reference_and_tie() {
        let p = Profile::new(15.0, 1.0, 0.3, 90.0, 1e-5, 500).unwrap();
        assert_eq!(p.count(), 94);
        assert!((p.effective_pitch() - 1.0026359532733382).abs() < 1e-12);
        assert!((30.0 * p.mouth() - 0.594155357496).abs() < 1e-12);
        assert!((15.0 * (p.step() - 2.0 * p.mouth()) - 0.408480595777).abs() < 1e-12);
        assert!((p.root() - 14.7).abs() < 1e-12);
        assert!((p.removed_area() * 20.0 - 168.08852486305145).abs() < 1e-8);
        assert_eq!(
            Profile::new(15.0, TAU * 15.0 / 20.5, 0.3, 90.0, 1e-5, 500)
                .unwrap()
                .count(),
            21
        );
    }
}
