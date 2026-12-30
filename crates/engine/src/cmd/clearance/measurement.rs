//! The unrounded evidence for one point-in-time markup. A mesh distance and a small
//! overlap classified as contact have no measured pair of nearest points.

#[derive(Clone, Copy, Debug, serde::Serialize)]
pub(crate) enum Measurement {
    Overlap { volume: f64, center: [f64; 3] },
    Gap { distance: f64, from: [f64; 3], to: [f64; 3] },
}

impl Measurement {
    pub fn overlap(volume: f64, center: [f64; 3]) -> Option<Self> {
        (volume.is_finite() && volume > 0.0 && center.into_iter().all(f64::is_finite)).then_some(Self::Overlap { volume, center })
    }

    pub fn gap(distance: f64, from: [f64; 3], to: [f64; 3], exact: Option<bool>, overlap: Option<f64>) -> Option<Self> {
        (exact != Some(false) && overlap.is_none() && distance.is_finite() && distance >= 0.0 && from.into_iter().chain(to).all(f64::is_finite))
            .then_some(Self::Gap { distance, from, to })
    }

    /// The overlap centre or the measured point on the first body. Keep both ends of a
    /// clearance within the same coordinate limits, even though only one gets a pin.
    pub fn point(self, limit: f64) -> Option<[f64; 3]> {
        let fits = |p: [f64; 3]| p.into_iter().all(|v| v.abs() <= limit);
        match self {
            Self::Overlap { center, .. } if fits(center) => Some(center),
            Self::Gap { from, to, .. } if fits(from) && fits(to) => Some(from),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Measurement;

    #[test]
    fn use_the_measured_center_without_rounding_or_clipping() {
        let p = [50.000_000_01, 35.0, 7.5];
        let m = Measurement::overlap(500.0, p).unwrap();
        assert_eq!(m.point(100.0), Some(p));
        assert_eq!(m.point(50.0), None);
        assert!(Measurement::overlap(f64::INFINITY, p).is_none());
        assert!(Measurement::overlap(0.0, p).is_none());
        assert!(Measurement::overlap(500.0, [f64::NAN; 3]).is_none());
    }

    #[test]
    fn the_first_endpoint_follows_the_body_order() {
        let (a, b) = ([60.0, 35.0, 8.0], [60.25, 35.0, 8.0]);
        let m = Measurement::gap(0.25, a, b, None, None).unwrap();
        assert_eq!(m.point(100.0), Some(a));
        assert_eq!(m.point(60.0), None);
        assert_eq!(Measurement::gap(0.25, b, a, Some(true), None).unwrap().point(100.0), Some(b));
        assert_eq!(Measurement::gap(0.0, a, a, None, None).unwrap().point(100.0), Some(a));
    }

    #[test]
    fn refuse_estimates_slivers_and_incomplete_evidence() {
        let a = [0.0; 3];
        assert!(Measurement::gap(0.0, a, a, Some(false), None).is_none());
        assert!(Measurement::gap(0.0, a, a, None, Some(0.001)).is_none());
        assert!(Measurement::gap(0.1, a, [f64::NAN; 3], None, None).is_none());
        assert!(Measurement::gap(f64::NAN, a, a, None, None).is_none());
        assert!(Measurement::gap(-1.0, a, a, None, None).is_none());
    }
}
