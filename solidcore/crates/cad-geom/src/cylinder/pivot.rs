//! A finite circular pin turning about a diameter at the middle of a straight bore.
//!
//! The bore is the Z axis. Positive tilt about Y inclines the top of the pin towards
//! +X. At height z the squared distance from the bore wall to the pin axis is
//! R² + z² - (x sin θ + z cos θ)². For fixed z the nearest wall point therefore
//! has |x| = R. As long as the axis stays inside the bore, its distance there is
//! R cos θ - |z sin θ|, least at the two opposite rims. Subtract the pin radius
//! for the signed margin. All lengths are in the same units.

use crate::interval::{Ivl, sin_cos_certified};

/// Concentric at zero tilt, with both midpoints at the origin.
#[derive(Clone, Copy, Debug)]
pub struct PinInBore {
    /// Radius of the cylindrical pin.
    pub pin_radius: f64,
    /// Distance from the pivot to either flat end of the pin.
    pub pin_half_length: f64,
    /// Radius of the through hole.
    pub bore_radius: f64,
    /// Distance from the pivot to either face of the plate.
    pub plate_half_thickness: f64,
}

/// Enclosures in the bore frame. Negating both points gives the opposite pair.
/// At zero tilt the whole rim ties and the representative is on +X.
#[derive(Clone, Copy, Debug)]
pub struct RimMargin {
    /// Signed tilt in radians.
    pub tilt: Ivl,
    /// Positive for clearance, zero for contact, negative for overlap.
    /// This is a radial margin from the pin axis, not penetration depth.
    pub margin: Ivl,
    /// Limiting point on the top rim.
    pub rim: [Ivl; 3],
    /// Its projection onto the cylindrical wall of the pin.
    pub pin: [Ivl; 3],
}

/// What the motion establishes, in increasing order of the travel parameter.
#[derive(Clone, Copy, Debug)]
pub enum Contact {
    /// Every pose in the requested interval is strictly clear.
    Clear,
    /// The initial pose already touches or overlaps.
    Initial(RimMargin),
    /// The first touch lies in this interval. Its lower end is clear and the upper
    /// end touches or overlaps. The enclosed witness points coincide at contact.
    First {
        /// Parameter interval containing the first touch.
        travel: Ivl,
        /// Bounds on the pose, margin and witnesses throughout the interval.
        bounds: RimMargin,
    },
    /// Only the prefix up to this remaining interval has been proved clear.
    /// Missing bounds, finite precision or the work limit can stop the proof.
    Unverified(Ivl),
}

/// Why the rim model cannot answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// A dimension is not finite and strictly positive.
    Dimensions,
    /// Travel is not a finite ordered interval or its requested resolution is invalid.
    Travel,
    /// The angular enclosure is non-finite or reversed.
    Tilt,
    /// The axis may reach the bore wall, or the pin may not extend far enough
    /// for the cylindrical wall to govern the margin.
    OutsideRimModel,
    /// The enclosing arithmetic exceeded the finite range.
    Overflow,
}

impl PinInBore {
    fn validate(self) -> Result<(), Refusal> {
        if [
            self.pin_radius,
            self.pin_half_length,
            self.bore_radius,
            self.plate_half_thickness,
        ]
        .into_iter()
        .all(|v| v.is_finite() && v > 0.0)
        {
            Ok(())
        } else {
            Err(Refusal::Dimensions)
        }
    }

    /// Enclose the margin over a signed tilt range, or use `Ivl::from(angle)`
    /// for a single pose. Both end disks must remain beyond the plate faces
    /// and the perpendicular from each limiting rim must land on the finite pin.
    pub fn rim_margin(self, tilt: Ivl) -> Result<RimMargin, Refusal> {
        self.validate()?;
        if !tilt.is_finite() {
            return Err(Refusal::Tilt);
        }
        if tilt.mag() >= std::f64::consts::FRAC_PI_2 {
            return Err(Refusal::OutsideRimModel);
        }

        // On this quadrant sine increases and cosine decreases. Evaluating only
        // their extrema avoids overestimating the range on a wide turn.
        let trig = |a| {
            if a == 0.0 {
                (Ivl::from(0.0), Ivl::from(1.0))
            } else {
                sin_cos_certified(Ivl::from(a))
            }
        };
        let (s0, c0) = trig(tilt.mig());
        let (s1, c1) = trig(tilt.mag());
        let sin = Ivl::new(s0.lo, s1.hi);
        let cos = Ivl::new(c1.lo, c0.hi);
        let radius = Ivl::from(self.bore_radius);
        let half = Ivl::from(self.plate_half_thickness);
        let distance = radius.mul_ulp(cos).sub_ulp(half.mul_ulp(sin));
        // The axial station R sin a + h cos a increases until its derivative
        // (the distance above) vanishes. The lowest point of the top disk falls.
        let station = radius.mul_ulp(s1).add_ulp(half.mul_ulp(c1));
        let end = c1
            .mul_ulp(Ivl::from(self.pin_half_length))
            .sub_ulp(s1.mul_ulp(Ivl::from(self.pin_radius)));
        if !distance.is_finite() || !station.is_finite() || !end.is_finite() {
            return Err(Refusal::Overflow);
        }
        if distance.lo <= 0.0 || station.hi >= self.pin_half_length || end.lo <= half.hi {
            return Err(Refusal::OutsideRimModel);
        }

        let margin = distance.sub_ulp(Ivl::from(self.pin_radius));
        // Reflection only swaps and negates endpoints, with no rounding.
        let orient = |x: Ivl| {
            if tilt.lo >= 0.0 {
                x
            } else if tilt.hi < 0.0 {
                Ivl::new(-x.hi, -x.lo)
            } else {
                Ivl::new(-x.mag(), x.mag())
            }
        };
        let x = orient(radius.sub_ulp(margin.mul_ulp(cos)));
        let z = half.add_ulp(margin.mul_ulp(sin));
        if !margin.is_finite() || !x.is_finite() || !z.is_finite() {
            return Err(Refusal::Overflow);
        }
        Ok(RimMargin {
            tilt,
            margin,
            rim: [orient(radius), Ivl::from(0.0), half],
            pin: [x, Ivl::from(0.0), z],
        })
    }

    /// Find the first rim contact on a continuous path, allowing reversals.
    ///
    /// For every closed parameter span, `tilt` must enclose **all** its signed
    /// angles in radians, including rounding error. Return `None` if only
    /// samples are known. A hull of endpoint samples is insufficient unless
    /// the angle is known to be monotone on that span.
    ///
    /// At most `budget` calls to `tilt` are made. `resolution` bounds the width
    /// of a returned first-contact bracket in the units of `travel`.
    pub fn first_contact(
        self,
        travel: Ivl,
        resolution: f64,
        budget: usize,
        tilt: impl Fn(Ivl) -> Option<Ivl>,
    ) -> Result<Contact, Refusal> {
        self.validate()?;
        if !travel.is_finite() || !resolution.is_finite() || resolution <= 0.0 {
            return Err(Refusal::Travel);
        }
        let mut calls = 0..budget;
        let mut read = |span| calls.next().and_then(|_| tilt(span));
        let Some(start) = read(Ivl::from(travel.lo)) else {
            return Ok(Contact::Unverified(travel));
        };
        let initial = self.rim_margin(start)?;
        if initial.margin.hi <= 0.0 {
            return Ok(Contact::Initial(initial));
        }
        if initial.margin.lo <= 0.0 {
            return Ok(Contact::Unverified(travel));
        }
        if travel.lo == travel.hi {
            return Ok(Contact::Clear);
        }

        // Visit the left child first. Only a strictly positive bound for a
        // whole span advances the clear prefix, even after a clear sample.
        let mut lo = travel.lo;
        let mut ends = vec![travel.hi];
        while let Some(hi) = ends.pop() {
            let span = Ivl::new(lo, hi);
            let remaining = Contact::Unverified(Ivl::new(lo, travel.hi));
            let Some(angles) = read(span) else {
                return Ok(remaining);
            };
            match self.rim_margin(angles) {
                Ok(bounds) if bounds.margin.lo > 0.0 => {
                    lo = hi;
                    continue;
                }
                Ok(bounds) if Ivl::from(hi).sub_ulp(Ivl::from(lo)).hi <= resolution => {
                    let Some(last) = read(Ivl::from(hi)) else {
                        return Ok(remaining);
                    };
                    // The point enclosure can be wider than the one for the span.
                    let endpoint = match self.rim_margin(last) {
                        Ok(at) => at,
                        Err(Refusal::OutsideRimModel) => return Ok(remaining),
                        Err(reason) => return Err(reason),
                    };
                    if endpoint.margin.hi <= 0.0 {
                        return Ok(Contact::First {
                            travel: span,
                            bounds,
                        });
                    }
                }
                // A loose angular bound can put an end in the plate. Split
                // until the whole span is valid before claiming a crossing.
                Ok(_) | Err(Refusal::OutsideRimModel) => {}
                Err(reason) => return Err(reason),
            }
            let mid = lo.midpoint(hi);
            if mid <= lo || mid >= hi {
                return Ok(remaining);
            }
            ends.push(hi);
            ends.push(mid);
        }
        Ok(Contact::Clear)
    }
}
