//! Pcurves: an edge in its face's surface parameters, (u, v). 2D B-splines only, as SMLib keeps
//! its UV trim curves (`SmBSplineCurve`); 2D lines and arcs are exact as degree-1 and rational
//! quadratic splines. Evaluating one is the kernel's.
use serde::{Deserialize, Serialize};

use super::{Budget, Result, knots, numbers, require};

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Curve2 {
    Spline {
        knots: Vec<f64>,
        points: Vec<[f64; 2]>,
    },
    /// Homogeneous `[u*w, v*w, w]` coefficients.
    RationalSpline {
        knots: Vec<f64>,
        homogeneous: Vec<[f64; 3]>,
    },
}

impl<'de> Deserialize<'de> for Curve2 {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        let reader = crate::tagged::TaggedReader::deserialize_from(deserializer)?;
        Self::deserialize_tagged(reader).map_err(serde::de::Error::custom)
    }
}

impl Curve2 {
    #[inline(never)]
    fn deserialize_tagged(
        mut r: crate::tagged::TaggedReader,
    ) -> std::result::Result<Self, crate::tagged::TaggedError> {
        let tag = r.take_tag("kind")?;
        match tag.as_str() {
            "spline" => {
                let knots = r.req("knots")?;
                let points = r.req("points")?;
                r.deny_unknown(&["knots", "points"])?;
                Ok(Self::Spline { knots, points })
            }
            "rational_spline" => {
                let knots = r.req("knots")?;
                let homogeneous = r.req("homogeneous")?;
                r.deny_unknown(&["knots", "homogeneous"])?;
                Ok(Self::RationalSpline { knots, homogeneous })
            }
            other => Err(crate::tagged::TaggedReader::unknown_variant(
                other,
                &["spline", "rational_spline"],
            )),
        }
    }

    /// The active parameter interval `[knots[degree], knots[count]]`.
    pub fn interval(&self) -> Option<[f64; 2]> {
        let (k, count) = match self {
            Curve2::Spline { knots, points } => (knots, points.len()),
            Curve2::RationalSpline { knots, homogeneous } => (knots, homogeneous.len()),
        };
        let degree = k.len().checked_sub(count.checked_add(1)?)?;
        Some([*k.get(degree)?, *k.get(count)?])
    }
}

pub(super) fn curve2(c: &Curve2, budget: &mut Budget) -> Result<()> {
    budget.add(1)?;
    match c {
        Curve2::Spline { knots: k, points } => {
            knots(k, points.len(), budget)?;
            budget.add(points.len())?;
            numbers(points.iter().flatten().copied())
        }
        Curve2::RationalSpline {
            knots: k,
            homogeneous,
        } => {
            knots(k, homogeneous.len(), budget)?;
            budget.add(homogeneous.len())?;
            numbers(homogeneous.iter().flatten().copied())?;
            require(
                homogeneous.iter().all(|p| p[2] >= 1e-12),
                "non-positive rational weight",
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pcurves_validate_and_round_trip() {
        let line = Curve2::Spline {
            knots: vec![0., 0., 1., 1.],
            points: vec![[0., 0.], [1., 2.]],
        };
        curve2(&line, &mut Budget::input()).unwrap();
        assert_eq!(line.interval(), Some([0., 1.]));
        assert_eq!(
            serde_json::from_str::<Curve2>(&serde_json::to_string(&line).unwrap()).unwrap(),
            line
        );
        let bad = Curve2::RationalSpline {
            knots: vec![0., 0., 1., 1.],
            homogeneous: vec![[0., 0., 1.], [1., 2., 0.]],
        };
        assert!(curve2(&bad, &mut Budget::input()).is_err());
        let nan = Curve2::Spline {
            knots: vec![0., 0., 1., 1.],
            points: vec![[0., f64::NAN], [1., 2.]],
        };
        assert!(curve2(&nan, &mut Budget::input()).is_err());
    }
}
