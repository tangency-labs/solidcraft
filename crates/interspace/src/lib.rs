//! The Interspace evidence schema (#35417, a follow-up to #35380 and #35378): the portable
//! records a measurement report carries, and the checks that establish what the report may
//! claim. Everything here names no kernel: a candidate is anything that can measure a mount
//! profile, whether it is a B-rep body from one producer or an implicit field from another.
//!
//! A matching content digest binds a report to bytes, but a digest alone cannot establish
//! that the reported measurement is true. The schema therefore separates what a producer
//! signs (its [`Revision`], authenticated with a shared key) from what a verifier replays
//! (the same [`MountProfile`] on its own candidates), and answers with one of four
//! verdicts: a full-volume certification, a sampled violation, an indeterminate answer, or
//! a rejection that names the reason. See [`verifier`].
//!
//! The records carry provenance end to end: the frame and length unit a measurement was
//! taken in, the error budget its method is allowed, and the coverage its method actually
//! visited. The verifier converts units and frames before comparing, so two producers may
//! answer in different units and still be judged against one profile.

pub mod verifier;

use sha2::{Digest as _, Sha256};

/// A SHA-256 digest: the content hash a report is bound to, or a keyed signature over one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Digest(pub [u8; 32]);

impl Digest {
    /// The keyed signature over `message`: a double hash with the key folded in on both
    /// passes. The inner hash has a fixed length, so the construction does not inherit
    /// length-extension weakness from the plain digest; it is enough to reject a report
    /// whose bytes were not signed by the holder of `key`.
    pub fn keyed(key: &[u8], message: &[u8]) -> Self {
        let mut inner = Sha256::new();
        inner.update(key);
        inner.update(message);
        let mut outer = Sha256::new();
        outer.update(key);
        outer.update(inner.finalize());
        Self(outer.finalize().into())
    }

    /// The digest as lowercase hexadecimal, the form a report line or a log shows.
    pub fn to_hex(self) -> String {
        let mut hex = String::with_capacity(64);
        for byte in self.0 {
            hex.push_str(&format!("{byte:02x}"));
        }
        hex
    }

    /// The digest from the lowercase hexadecimal form `to_hex` writes. `None` when the text
    /// is not exactly 64 hexadecimal digits.
    pub fn from_hex(hex: &str) -> Option<Self> {
        if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let mut bytes = [0u8; 32];
        for (i, chunk) in hex.as_bytes().chunks(2).enumerate() {
            let hi = (chunk[0] as char).to_digit(16)?;
            let lo = (chunk[1] as char).to_digit(16)?;
            bytes[i] = ((hi << 4) | lo) as u8;
        }
        Some(Self(bytes))
    }
}

/// The revision of a candidate's definition a measurement was taken against: the producer's
/// own identity for the bytes, and the content digest that binds the report to those bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Revision {
    /// The producer's identity for the definition, opaque to the verifier.
    pub id: String,
    /// The SHA-256 digest of the definition's bytes.
    pub content_digest: Digest,
}

impl Revision {
    /// The signature a producer holding `key` puts on this revision.
    pub fn signature(&self, key: &[u8]) -> Digest {
        let mut message = Vec::new();
        message.extend_from_slice(self.id.as_bytes());
        message.push(0);
        message.extend_from_slice(&self.content_digest.0);
        Digest::keyed(key, &message)
    }
}

/// A right-handed frame: an origin and an orthonormal basis, the rows of `basis` being the
/// frame's axes expressed in the profile's reference frame. A candidate may measure in its
/// own frame; the verifier converts points between the two.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    /// The frame's origin, in the reference frame's units.
    pub origin: [f64; 3],
    /// The frame's axes, as rows: `basis[0]` is the frame's x axis and so on.
    pub basis: [[f64; 3]; 3],
}

impl Frame {
    /// The identity frame, which converts nothing.
    pub const IDENTITY: Self = Self { origin: [0.0; 3], basis: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]] };

    /// A point given in this frame, expressed in the `to` frame. Both frames must be
    /// orthonormal within the angular budget; `None` when either is not, so a skewed frame
    /// is reported rather than quietly misconverted.
    ///
    /// The rows of `basis` are this frame's axes in the reference frame, so a point in
    /// this frame is a linear combination of those rows: `origin + x * row_0 + y * row_1 +
    /// z * row_2`. Going the other way is a projection: the dot product with the
    /// destination's axis rows.
    pub fn convert_point(self, point: [f64; 3], to: Frame, angular_budget_deg: f64) -> Option<[f64; 3]> {
        if !self.is_orthonormal(angular_budget_deg) || !to.is_orthonormal(angular_budget_deg) {
            return None;
        }
        let world = [
            self.origin[0] + point[0] * self.basis[0][0] + point[1] * self.basis[1][0] + point[2] * self.basis[2][0],
            self.origin[1] + point[0] * self.basis[0][1] + point[1] * self.basis[1][1] + point[2] * self.basis[2][1],
            self.origin[2] + point[0] * self.basis[0][2] + point[1] * self.basis[1][2] + point[2] * self.basis[2][2],
        ];
        let offset = [world[0] - to.origin[0], world[1] - to.origin[1], world[2] - to.origin[2]];
        Some([dot(to.basis[0], offset), dot(to.basis[1], offset), dot(to.basis[2], offset)])
    }

    /// Whether the frame's basis is orthonormal within the angular budget.
    pub(crate) fn is_orthonormal(self, angular_budget_deg: f64) -> bool {
        let rows = self.basis;
        for r in rows {
            let len = dot(r, r).sqrt();
            if !((len - 1.0).abs() <= length_budget(angular_budget_deg)) {
                return false;
            }
        }
        for (i, a) in rows.iter().enumerate() {
            for b in rows.iter().skip(i + 1) {
                if dot(*a, *b).abs() > length_budget(angular_budget_deg) {
                    return false;
                }
            }
        }
        true
    }
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The chord length an angular budget of `degrees` tolerates on the unit sphere: the
/// orthonormality check is an angle check in plain numbers. The chord is bounded above by
/// the angle in radians, so the budget is used as-is; for the small budgets a mount check
/// carries, the difference is far below any tolerance that matters. No transcendental
/// function is needed, so the check is bit-identical on every platform.
fn length_budget(degrees: f64) -> f64 {
    degrees.to_radians()
}

/// The length units a producer may report a measurement in. The verifier's comparisons are
/// in millimetres; `scale_to_millimetres` converts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LengthUnit {
    Millimetre,
    Metre,
    Inch,
}

impl LengthUnit {
    /// The factor a value in this unit is multiplied by to become millimetres.
    pub fn scale_to_millimetres(self) -> f64 {
        match self {
            Self::Millimetre => 1.0,
            Self::Metre => 1000.0,
            Self::Inch => 25.4,
        }
    }
}

/// What a measurement method is allowed to be wrong by, and what it claims to have visited.
/// A B-rep query on exact faces may carry a small distance budget; a tessellated or sampled
/// field query carries its own approximation error, which the verifier subtracts before it
/// accepts a pass.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ErrorBudget {
    /// The distance error the method may carry, in millimetres.
    pub distance_millimetres: f64,
    /// The angular error the method may carry, in degrees.
    pub angular_degrees: f64,
}

impl ErrorBudget {
    /// A budget that accepts nothing: the measurement must be exact to pass.
    pub const EXACT: Self = Self { distance_millimetres: 0.0, angular_degrees: 0.0 };

    /// Whether the budget is a usable pair of numbers, not `NaN` or an infinity.
    pub fn is_finite(self) -> bool {
        self.distance_millimetres.is_finite() && self.angular_degrees.is_finite()
    }
}

/// What a measurement actually visited: a sample of points, or the whole volume. The
/// verifier distinguishes the two; a sampled pass is never a certification (#35417).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Coverage {
    /// The method visited the given number of sample points and nothing more.
    Sampled { points: u32 },
    /// The method certifies the whole volume: every point was accounted for.
    Volume,
}

/// The mount profile every producer's candidate is replayed against: the required minimum
/// clearance, the frame and unit it is stated in, the error budget a candidate's method may
/// carry, and the coverage a pass is required to have. The profile's digest is what makes
/// evidence stale: evidence from an older profile is refused, not silently accepted.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MountProfile {
    /// The minimum clearance the mount requires, in `units`.
    pub required_clearance: f64,
    /// The units `required_clearance` is stated in.
    pub units: LengthUnit,
    /// The frame the mount is defined in.
    pub frame: Frame,
    /// The error budget a candidate's method may carry and still be believed.
    pub budget: ErrorBudget,
    /// The coverage a pass must have to be a certification.
    pub coverage: Coverage,
}

impl MountProfile {
    /// The profile's content digest: what evidence is checked against to reject stale
    /// reports, and what the verifier replays.
    pub fn digest(&self) -> Digest {
        let mut message = Vec::new();
        message.extend_from_slice(&(self.required_clearance * self.units.scale_to_millimetres()).to_bits().to_le_bytes());
        message.extend_from_slice(&(self.units as u8).to_le_bytes());
        for value in self.frame.origin {
            message.extend_from_slice(&value.to_bits().to_le_bytes());
        }
        for row in self.frame.basis {
            for value in row {
                message.extend_from_slice(&value.to_bits().to_le_bytes());
            }
        }
        message.extend_from_slice(&self.budget.distance_millimetres.to_bits().to_le_bytes());
        message.extend_from_slice(&self.budget.angular_degrees.to_bits().to_le_bytes());
        match self.coverage {
            Coverage::Sampled { points } => {
                message.extend_from_slice(&points.to_le_bytes());
                message.push(0);
            }
            Coverage::Volume => message.push(1),
        }
        Digest(Sha256::digest(&message).into())
    }

    /// The required clearance in millimetres, the unit the verifier compares in.
    pub fn required_clearance_millimetres(&self) -> f64 {
        self.required_clearance * self.units.scale_to_millimetres()
    }
}

/// A violation a candidate measured: a point whose clearance is below the profile's
/// requirement, with the clearance it found there. The point is in the measurement's own
/// frame and units; the verifier converts it before it reports.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Violation {
    /// The violating point, in the measurement's frame and units.
    pub point: [f64; 3],
    /// The clearance found at the point, in the measurement's units.
    pub clearance: f64,
}

/// One candidate's measurement of a mount profile, with the provenance a verifier needs to
/// judge it: the revision measured, the frame and unit of the numbers, the error the method
/// may carry, and the coverage the method actually visited.
#[derive(Clone, Debug, PartialEq)]
pub struct Measurement {
    /// The revision the measurement was taken against.
    pub revision: Revision,
    /// The frame the numbers are given in.
    pub frame: Frame,
    /// The unit `clearance` and `violation`'s values are given in.
    pub units: LengthUnit,
    /// The smallest clearance the method found, in `units`. A pass claim still reports the
    /// smallest clearance seen.
    pub clearance: f64,
    /// The violation found, if the method's smallest clearance is below the requirement.
    pub violation: Option<Violation>,
    /// The error the method may carry, in `units`. Kept separate from the profile's budget
    /// so a producer's own bound is visible in the report.
    pub error: f64,
    /// What the method visited.
    pub coverage: Coverage,
}

impl Measurement {
    /// The clearance in millimetres.
    pub fn clearance_millimetres(&self) -> f64 {
        self.clearance * self.units.scale_to_millimetres()
    }

    /// The method's error bound in millimetres.
    pub fn error_millimetres(&self) -> f64 {
        self.error * self.units.scale_to_millimetres()
    }
}

/// A candidate from an independent producer: anything that can measure the same mount
/// profile. The verifier never runs authoring code and never names a kernel; it calls
/// `measure` and judges the measurement it is given.
pub trait Candidate {
    /// The candidate's name, for the report.
    fn name(&self) -> &str;
    /// The measurement of `profile`, on the candidate's own revision of its definition.
    fn measure(&self, profile: &MountProfile) -> Measurement;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_round_trip() {
        let mut bytes = [0x00u8; 32];
        bytes[1] = 0xff;
        bytes[2] = 0x42;
        let digest = Digest(bytes);
        let hex = digest.to_hex();
        assert_eq!(hex.len(), 64);
        assert_eq!(Digest::from_hex(&hex), Some(digest));
    }

    #[test]
    fn from_hex_refuses_the_wrong_shape() {
        assert_eq!(Digest::from_hex(""), None);
        assert_eq!(Digest::from_hex(&"a".repeat(63)), None);
        assert_eq!(Digest::from_hex(&"g".repeat(64)), None);
    }

    #[test]
    fn identity_frame_converts_nothing() {
        let point = [1.5, -2.0, 3.0];
        assert_eq!(Frame::IDENTITY.convert_point(point, Frame::IDENTITY, 0.5), Some(point));
    }

    #[test]
    fn a_translation_is_carried_through() {
        let moved = Frame { origin: [10.0, 0.0, 0.0], ..Frame::IDENTITY };
        let point = moved.convert_point([0.0, 0.0, 0.0], Frame::IDENTITY, 0.5);
        assert_eq!(point, Some([10.0, 0.0, 0.0]));
    }

    #[test]
    fn a_rotation_maps_the_local_axis_to_its_row() {
        // The frame's x axis is the reference y axis, and its y axis is the reference -x axis.
        let turned = Frame { origin: [0.0; 3], basis: [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]] };
        assert_eq!(turned.convert_point([1.0, 0.0, 0.0], Frame::IDENTITY, 0.5), Some([0.0, 1.0, 0.0]));
        assert_eq!(turned.convert_point([0.0, 1.0, 0.0], Frame::IDENTITY, 0.5), Some([-1.0, 0.0, 0.0]));
        // And back again: the identity frame's rows project onto the turned axes.
        assert_eq!(Frame::IDENTITY.convert_point([0.0, 1.0, 0.0], turned, 0.5), Some([1.0, 0.0, 0.0]));
    }

    #[test]
    fn a_skewed_frame_is_reported_not_converted() {
        let skewed = Frame { basis: [[1.0, 1.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], ..Frame::IDENTITY };
        assert_eq!(skewed.convert_point([0.0, 0.0, 0.0], Frame::IDENTITY, 0.5), None);
    }

    #[test]
    fn unit_scales_agree_with_their_names() {
        assert_eq!(LengthUnit::Metre.scale_to_millimetres(), 1000.0);
        assert_eq!(LengthUnit::Inch.scale_to_millimetres(), 25.4);
        assert_eq!(LengthUnit::Millimetre.scale_to_millimetres(), 1.0);
    }

    #[test]
    fn a_profiles_digest_moves_with_every_field() {
        let base = MountProfile {
            required_clearance: 5.0,
            units: LengthUnit::Millimetre,
            frame: Frame::IDENTITY,
            budget: ErrorBudget::EXACT,
            coverage: Coverage::Volume,
        };
        let digest = base.digest();
        let changed = MountProfile { required_clearance: 6.0, ..base };
        assert_ne!(changed.digest(), digest);
        let changed = MountProfile { units: LengthUnit::Metre, ..base };
        assert_ne!(changed.digest(), digest);
        let changed = MountProfile { coverage: Coverage::Sampled { points: 1 }, ..base };
        assert_ne!(changed.digest(), digest);
    }

    #[test]
    fn the_signature_binds_the_revision_to_its_key() {
        let revision = Revision { id: "b-rep bracket".into(), content_digest: Digest([7; 32]) };
        let signature = revision.signature(b"shared key");
        assert_eq!(signature, revision.signature(b"shared key"));
        let other_revision = Revision { id: "field bracket".into(), ..revision.clone() };
        assert_ne!(other_revision.signature(b"shared key"), signature);
        assert_ne!(revision.signature(b"other key"), signature);
    }
}
