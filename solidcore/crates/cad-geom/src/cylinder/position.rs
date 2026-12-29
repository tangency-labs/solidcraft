//! A straight axis in a cylindrical position zone and the radial clearance of parallel cylinders.
//!
//! Use one fixed orthonormal frame throughout. The nominal bore axis is Z, offsets are
//! transverse (X, Y), and all lengths have the same unit. The caller supplies the effective
//! zone diameter. No datum motion, material bonus, surface error or distribution is inferred.

use crate::det::hypot;
use crate::exact::significand_exponent;
use crate::interval::Ivl;

/// Why a position or clearance calculation could not be made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The zone diameter must be finite and nonnegative.
    ZoneDiameter,
    /// The ends need finite coordinates at two different axial stations.
    AxisEnds,
    /// A transverse offset has a non-finite component.
    Offset,
    /// Bore diameters must be finite, positive and ordered.
    BoreDiameter,
    /// Pin diameters must be finite, positive and ordered.
    PinDiameter,
    /// A radius, distance or result cannot be represented with finite bounds.
    OutOfRange,
}

/// A closed cylindrical zone about Z.
#[derive(Clone, Copy, Debug)]
pub struct Zone {
    radius: f64,
}

/// Evidence for the position requirement alone.
#[derive(Clone, Copy, Debug)]
pub struct Position {
    /// Radial distances at the first and last controlled sections, rounded for reporting.
    pub end_radii: [f64; 2],
    /// Whether the entire segment lies in the closed zone.
    pub within: bool,
}

/// An analytic clearance extremum and one admissible choice of sizes and position.
#[derive(Clone, Copy, Debug)]
pub struct Extreme {
    /// Signed radial clearance enclosing the ideal extremum and the rounded witness.
    pub clearance: Ivl,
    /// Bore axis offset in the fixed frame.
    pub bore_offset: [f64; 2],
    /// Bore diameter used here.
    pub bore_diameter: f64,
    /// Pin diameter used here.
    pub pin_diameter: f64,
}

/// The two ends of the radial clearance range over all permitted bore offsets and sizes.
#[derive(Clone, Copy, Debug)]
pub struct ClearanceRange {
    /// Least clearance, possibly interference.
    pub minimum: Extreme,
    /// Greatest clearance, possibly still interference.
    pub maximum: Extreme,
}

impl Zone {
    /// Construct from a diametral position requirement. Zero permits only the nominal axis.
    pub fn from_diameter(diameter: f64) -> Result<Self, Error> {
        if !diameter.is_finite() || diameter < 0.0 {
            return Err(Error::ZoneDiameter);
        }
        let radius = diameter * 0.5;
        if radius * 2.0 != diameter {
            return Err(Error::OutOfRange);
        }
        Ok(Self { radius })
    }

    /// Check the two ends of a straight axis clipped to its controlled length.
    /// Each point is [x, y, z] in the fixed frame. Every intervening transverse offset
    /// is a convex combination of the two ends, so the disk contains all or misses an end.
    pub fn check_axis(self, [x, y, z]: [f64; 3], [u, v, w]: [f64; 3]) -> Result<Position, Error> {
        if z == w || ![x, y, z, u, v, w].into_iter().all(f64::is_finite) {
            return Err(Error::AxisEnds);
        }
        let end_radii = [hypot(x, y), hypot(u, v)];
        if !end_radii.into_iter().all(f64::is_finite) {
            return Err(Error::OutOfRange);
        }
        Ok(Position {
            end_radii,
            within: self.contains([x, y]) && self.contains([u, v]),
        })
    }

    // Test x² + y² <= r² exactly on the supplied doubles. A rounded hypot can hide
    // a small second coordinate when the first is already on the rim.
    fn contains(self, [x, y]: [f64; 2]) -> bool {
        let (a, b) = (x.abs().max(y.abs()), x.abs().min(y.abs()));
        if a >= self.radius {
            return a == self.radius && b == 0.0;
        }
        let (r, er) = significand_exponent(self.radius);
        let (s, ea) = significand_exponent(a);
        let (t, eb) = significand_exponent(b);
        if er - ea >= 2 {
            return true; // b <= a < r / 2
        }
        // In units of a's last bit, r now has at most 54 bits. The positive
        // difference fits in 108 bits. Compare in b's units without overflowing.
        let r = u128::from(r) << (er - ea);
        let remaining = r * r - u128::from(s) * u128::from(s);
        let shift = (2 * (ea - eb)) as u32;
        shift > remaining.leading_zeros() || (remaining << shift) >= u128::from(t) * u128::from(t)
    }

    /// Extremes for parallel round cylinders, independent inclusive diameter limits
    /// [min, max], a fixed pin and a bore free to occupy this entire disk.
    ///
    /// For pin offset length q and zone radius R, the triangle inequality gives
    /// distances from max(0, q - R) to q + R. The opposite rim attains the latter.
    /// The nearest point is the pin itself inside the disk, otherwise the facing rim.
    /// Clearance increases with bore size and decreases with pin size and distance.
    pub fn clearance_range(
        self,
        bore: [f64; 2],
        pin: [f64; 2],
        pin_offset: [f64; 2],
    ) -> Result<ClearanceRange, Error> {
        validate_sizes(bore, pin)?;
        let [small_bore, large_bore] = bore;
        let [small_pin, large_pin] = pin;
        let [x, y] = offset(pin_offset)?;
        let q = length(Ivl::from(x), Ivl::from(y));
        let radius = Ivl::from(self.radius);
        let rim = if x == 0.0 && y == 0.0 {
            [self.radius, 0.0]
        } else {
            // Scale before normalising even for a subnormal pin offset. Round each
            // component towards zero so the witness stays inside the disk.
            let scale = Ivl::from(x.abs().max(y.abs()));
            let [u, v] = [x, y].map(|c| Ivl::from(c.abs()).div_ulp(scale));
            let norm = length(u, v);
            let projected = |c: Ivl| c.div_ulp(norm).mul_ulp(radius).mig();
            [projected(u).copysign(x), projected(v).copysign(y)]
        };
        let (near, nearest) = if self.contains(pin_offset) {
            (pin_offset, Ivl::from(0.0))
        } else {
            (rim, q.sub_ulp(radius))
        };
        let far = rim.map(|c| -c);
        let extreme =
            |bore_diameter, pin_diameter, bore_offset, separation| -> Result<Extreme, Error> {
                let ideal = margin(bore_diameter, pin_diameter, separation)?;
                let actual =
                    radial_clearance(bore_diameter, pin_diameter, bore_offset, pin_offset)?;
                Ok(Extreme {
                    clearance: ideal.hull(actual),
                    bore_offset,
                    bore_diameter,
                    pin_diameter,
                })
            };
        Ok(ClearanceRange {
            minimum: extreme(small_bore, large_pin, far, q.add_ulp(radius))?,
            maximum: extreme(large_bore, small_pin, near, nearest)?,
        })
    }
}

/// Signed radial clearance at one placement of two parallel cylinders. This calculation
/// is independent of any position requirement. A wholly negative interval means
/// interference, a wholly positive one means clearance. An interval spanning zero
/// does not establish either sign.
pub fn radial_clearance(
    bore_diameter: f64,
    pin_diameter: f64,
    bore_offset: [f64; 2],
    pin_offset: [f64; 2],
) -> Result<Ivl, Error> {
    validate_sizes([bore_diameter; 2], [pin_diameter; 2])?;
    let [x, y] = offset(bore_offset)?;
    let [u, v] = offset(pin_offset)?;
    let dx = Ivl::from(x).sub_ulp(Ivl::from(u));
    let dy = Ivl::from(y).sub_ulp(Ivl::from(v));
    margin(bore_diameter, pin_diameter, length(dx, dy))
}

fn validate_sizes([a, b]: [f64; 2], [c, d]: [f64; 2]) -> Result<(), Error> {
    if !(0.0 < a && a <= b && b.is_finite()) {
        return Err(Error::BoreDiameter);
    }
    if !(0.0 < c && c <= d && d.is_finite()) {
        return Err(Error::PinDiameter);
    }
    Ok(())
}

fn offset(point: [f64; 2]) -> Result<[f64; 2], Error> {
    point
        .into_iter()
        .all(f64::is_finite)
        .then_some(point)
        .ok_or(Error::Offset)
}

// Scale before squaring so both tiny and very large separations retain their units.
fn length(x: Ivl, y: Ivl) -> Ivl {
    if !x.is_finite() || !y.is_finite() {
        return Ivl::whole();
    }
    if x.mag() == 0.0 || y.mag() == 0.0 {
        return Ivl::new(x.mig().max(y.mig()), x.mag().max(y.mag()));
    }
    let scale = Ivl::from(x.mag().max(y.mag()));
    let square = |v: Ivl| {
        let t = v.div_ulp(scale);
        t.mul_ulp(t)
    };
    square(x).add_ulp(square(y)).sqrt_ulp().mul_ulp(scale)
}

fn margin(bore: f64, pin: f64, distance: Ivl) -> Result<Ivl, Error> {
    let gap = Ivl::from(bore)
        .sub_ulp(Ivl::from(pin))
        .mul_ulp(Ivl::from(0.5))
        .sub_ulp(distance);
    gap.is_finite().then_some(gap).ok_or(Error::OutOfRange)
}
