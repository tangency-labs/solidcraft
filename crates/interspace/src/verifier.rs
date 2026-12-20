//! The verifier: it judges a producer's evidence against the mount profile, and replays
//! the same profile on candidates from independent producers. It never runs authoring
//! code, and its answers say what was actually established (#35417):
//!
//! - a pass with whole-volume coverage is a [`Verdict::Certified`] measurement;
//! - a violation found through sampling is a [`Verdict::SampledViolation`], named with the
//!   point it was found at, in the profile's frame and millimetres — not a certification;
//! - evidence whose profile digest is not the profile being replayed is
//!   [`Verdict::Rejected`] as stale, so an old report cannot ride along;
//! - evidence whose signature does not match its revision is [`Verdict::Rejected`] as
//!   forged, so a pass claim cannot be written by someone without the key;
//! - a pass claim without the coverage to back it, or with an error budget that swallows
//!   the margin, is [`Verdict::Indeterminate`], with the reason.

use crate::{Candidate, Coverage, Measurement, MountProfile, Revision};

/// A piece of evidence a producer hands the verifier: one measurement of one revision,
/// signed, and bound to one mount profile by its digest.
#[derive(Clone, Debug, PartialEq)]
pub struct Evidence {
    /// The producer's name, for the report.
    pub producer: String,
    /// The revision the measurement was taken against.
    pub revision: Revision,
    /// The producer's signature over the revision.
    pub signature: crate::Digest,
    /// The digest of the mount profile the measurement was taken against.
    pub profile_digest: crate::Digest,
    /// The measurement itself.
    pub measurement: Measurement,
}

/// Why a verdict is indeterminate: the verifier cannot establish the claim, and says what
/// is missing rather than passing or refusing it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Uncertain {
    /// The measurement visited nothing, or less than the profile's pass requires.
    MissingCoverage,
    /// The method's error bound, once the profile's budget is subtracted, leaves no
    /// margin over the required clearance: the pass could be an artefact of the method.
    ErrorExceedsMargin,
    /// The measurement's numbers are not usable values (`NaN` or an infinity).
    NotFinite,
    /// The measurement was taken in a frame the verifier cannot convert to the profile's.
    FrameUnconvertible,
}

/// Why evidence is refused outright.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Rejection {
    /// The evidence's profile digest is not the digest of the profile being replayed.
    StaleEvidence { reported: String, replayed: String },
    /// The signature does not match the revision it is filed under.
    ForgedClaim { expected: String, found: String },
}

/// What the verifier establishes about one candidate against one mount profile.
#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    /// Every point of the volume is accounted for and clears the requirement: a
    /// certification, not a sample.
    Certified { clearance_millimetres: f64 },
    /// A violation found by sampling: real at the point measured, but nothing is claimed
    /// about the rest of the volume.
    SampledViolation(ViolationReport),
    /// The verifier cannot establish the claim; the reason says what is missing.
    Indeterminate { reason: Uncertain },
    /// The evidence is refused; the reason says why.
    Rejected { reason: Rejection },
}

/// A violation reported in the profile's frame and millimetres, wherever it was measured.
#[derive(Clone, Debug, PartialEq)]
pub struct ViolationReport {
    /// The violating point, converted into the profile's frame, in millimetres.
    pub point: [f64; 3],
    /// The clearance found at the point, in millimetres.
    pub clearance_millimetres: f64,
}

/// The verification of one piece of evidence against one mount profile.
///
/// The order of the checks matters: authenticity first (a forged report is refused whatever
/// it claims), then freshness against the profile being replayed, then the measurement
/// itself. Coverage is checked before the error budget, so a claim with no coverage is
/// indeterminate rather than accidentally certified by a zero error.
pub fn verify(profile: &MountProfile, key: &[u8], evidence: &Evidence) -> Verdict {
    // Authenticity: the signature must match the revision it is filed under.
    let expected = evidence.revision.signature(key);
    if expected != evidence.signature {
        return Verdict::Rejected { reason: Rejection::ForgedClaim { expected: expected.to_hex(), found: evidence.signature.to_hex() } };
    }
    // Freshness: the evidence must have been taken against the profile being replayed.
    let replayed = profile.digest();
    if evidence.profile_digest != replayed {
        return Verdict::Rejected { reason: Rejection::StaleEvidence { reported: evidence.profile_digest.to_hex(), replayed: replayed.to_hex() } };
    }

    let m = &evidence.measurement;
    let clearance = m.clearance_millimetres();
    let error = m.error_millimetres();
    if !clearance.is_finite() || !error.is_finite() || !profile.budget.is_finite() {
        return Verdict::Indeterminate { reason: Uncertain::NotFinite };
    }

    // The violation, if any, is reported in the profile's frame and millimetres.
    let violation = match &m.violation {
        Some(v) => {
            // The point is in the measurement's units first, then its frame: both converted
            // before the report, so the answer is in the profile's frame and millimetres.
            let scale = m.units.scale_to_millimetres();
            let point_in_millimetres = [v.point[0] * scale, v.point[1] * scale, v.point[2] * scale];
            let point = match m.frame.convert_point(point_in_millimetres, profile.frame, profile.budget.angular_degrees) {
                Some(point) => point,
                None => return Verdict::Indeterminate { reason: Uncertain::FrameUnconvertible },
            };
            let clearance_millimetres = v.clearance * m.units.scale_to_millimetres();
            if !clearance_millimetres.is_finite() {
                return Verdict::Indeterminate { reason: Uncertain::NotFinite };
            }
            Some(ViolationReport { point, clearance_millimetres })
        }
        None => None,
    };

    // Coverage: a sampled pass is never a certification, and no coverage is no answer.
    match (m.coverage, profile.coverage) {
        (Coverage::Sampled { points: 0 }, _) => {
            return Verdict::Indeterminate { reason: Uncertain::MissingCoverage };
        }
        (Coverage::Sampled { .. }, Coverage::Volume) => {
            // The profile demands a certification the method cannot give. A sampled
            // violation is still real; a sampled pass is not.
            if let Some(report) = violation {
                return Verdict::SampledViolation(report);
            }
            return Verdict::Indeterminate { reason: Uncertain::MissingCoverage };
        }
        _ => {}
    }

    // Error budget: the method's own bound may not swallow the margin over the requirement.
    let required = profile.required_clearance_millimetres();
    let usable = profile.budget.distance_millimetres.max(0.0);
    if clearance - error.max(usable) < required {
        if let Some(report) = violation {
            return Verdict::SampledViolation(report);
        }
        return Verdict::Indeterminate { reason: Uncertain::ErrorExceedsMargin };
    }

    match violation {
        Some(report) => Verdict::SampledViolation(report),
        None => Verdict::Certified { clearance_millimetres: clearance },
    }
}

/// A candidate's replayed verdict, with the name of the producer it came from.
#[derive(Clone, Debug, PartialEq)]
pub struct Replayed {
    /// The candidate's name.
    pub candidate: String,
    /// What the replay established.
    pub verdict: Verdict,
}

/// Replay the same mount profile on every candidate: each candidate measures the profile
/// through its own method, the measurement is wrapped as evidence by its own revision, and
/// the verifier judges each independently. The profile's digest and the producers' shared
/// key are the only things the candidates must agree on; their units, frames, methods and
/// revisions may differ freely.
pub fn replay(profile: &MountProfile, key: &[u8], candidates: &[&dyn Candidate]) -> Vec<Replayed> {
    let digest = profile.digest();
    candidates
        .iter()
        .map(|candidate| {
            let measurement = candidate.measure(profile);
            let evidence = Evidence {
                producer: candidate.name().to_string(),
                signature: measurement.revision.signature(key),
                profile_digest: digest,
                revision: measurement.revision.clone(),
                measurement,
            };
            Replayed { candidate: candidate.name().to_string(), verdict: verify(profile, key, &evidence) }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Digest, ErrorBudget, Frame, LengthUnit, Violation};

    fn profile() -> MountProfile {
        MountProfile {
            required_clearance: 5.0,
            units: LengthUnit::Millimetre,
            frame: Frame::IDENTITY,
            budget: ErrorBudget { distance_millimetres: 0.01, angular_degrees: 0.1 },
            coverage: Coverage::Volume,
        }
    }

    fn signed_measurement(revision: &Revision, key: &[u8]) -> Evidence {
        let measurement = Measurement {
            revision: revision.clone(),
            frame: Frame::IDENTITY,
            units: LengthUnit::Millimetre,
            clearance: 6.0,
            violation: None,
            error: 0.0,
            coverage: Coverage::Volume,
        };
        Evidence {
            producer: "test".into(),
            signature: measurement.revision.signature(key),
            profile_digest: profile().digest(),
            revision: revision.clone(),
            measurement,
        }
    }

    #[test]
    fn a_volume_pass_with_margin_is_certified() {
        let revision = Revision { id: "b-rep".into(), content_digest: Digest([1; 32]) };
        let verdict = verify(&profile(), b"key", &signed_measurement(&revision, b"key"));
        assert_eq!(verdict, Verdict::Certified { clearance_millimetres: 6.0 });
    }

    #[test]
    fn a_forged_signature_is_refused_whoever_claims_what() {
        let revision = Revision { id: "b-rep".into(), content_digest: Digest([1; 32]) };
        let mut evidence = signed_measurement(&revision, b"key");
        // The claim says a generous pass, but no key signed it.
        evidence.measurement.clearance = 100.0;
        evidence.signature = Digest([9; 32]);
        let verdict = verify(&profile(), b"key", &evidence);
        assert_eq!(
            verdict,
            Verdict::Rejected { reason: Rejection::ForgedClaim { expected: revision.signature(b"key").to_hex(), found: Digest([9; 32]).to_hex() } }
        );
    }

    #[test]
    fn evidence_from_an_older_profile_is_stale() {
        let revision = Revision { id: "b-rep".into(), content_digest: Digest([1; 32]) };
        let mut evidence = signed_measurement(&revision, b"key");
        let mut older = profile();
        older.required_clearance = 4.0;
        evidence.profile_digest = older.digest();
        let verdict = verify(&profile(), b"key", &evidence);
        assert!(matches!(verdict, Verdict::Rejected { reason: Rejection::StaleEvidence { .. } }), "expected a stale rejection, got {verdict:?}");
    }

    #[test]
    fn a_pass_without_coverage_is_indeterminate_not_certified() {
        let revision = Revision { id: "mesh".into(), content_digest: Digest([2; 32]) };
        let mut evidence = signed_measurement(&revision, b"key");
        evidence.measurement.coverage = Coverage::Sampled { points: 0 };
        assert_eq!(verify(&profile(), b"key", &evidence), Verdict::Indeterminate { reason: Uncertain::MissingCoverage });
        evidence.measurement.coverage = Coverage::Sampled { points: 400 };
        assert_eq!(verify(&profile(), b"key", &evidence), Verdict::Indeterminate { reason: Uncertain::MissingCoverage });
    }

    #[test]
    fn an_error_that_swallows_the_margin_leaves_the_answer_indeterminate() {
        let revision = Revision { id: "mesh".into(), content_digest: Digest([3; 32]) };
        let mut evidence = signed_measurement(&revision, b"key");
        // 6 mm seen, but the method owns 1.5 mm of it against a 5 mm requirement.
        evidence.measurement.error = 1.5;
        assert_eq!(verify(&profile(), b"key", &evidence), Verdict::Indeterminate { reason: Uncertain::ErrorExceedsMargin });
        // The profile's own budget is honoured too, not only the producer's.
        evidence.measurement.error = 0.0;
        let mut wider = profile();
        wider.budget = ErrorBudget { distance_millimetres: 2.0, angular_degrees: 0.1 };
        evidence.profile_digest = wider.digest();
        assert_eq!(verify(&wider, b"key", &evidence), Verdict::Indeterminate { reason: Uncertain::ErrorExceedsMargin });
    }

    #[test]
    fn a_sampled_violation_is_reported_in_the_profiles_frame_and_units() {
        let revision = Revision { id: "field".into(), content_digest: Digest([4; 32]) };
        let mut evidence = signed_measurement(&revision, b"key");
        // The producer measured in metres, in a frame shifted 1 mm along x.
        let frame = Frame { origin: [1.0, 0.0, 0.0], ..Frame::IDENTITY };
        evidence.measurement.units = LengthUnit::Metre;
        evidence.measurement.frame = frame;
        evidence.measurement.clearance = 0.004;
        evidence.measurement.error = 0.0;
        evidence.measurement.coverage = Coverage::Sampled { points: 64 };
        evidence.measurement.violation = Some(Violation { point: [0.002, 0.0, 0.0], clearance: 0.002 });
        let verdict = verify(&profile(), b"key", &evidence);
        assert_eq!(
            verdict,
            Verdict::SampledViolation(ViolationReport {
                // 1 mm of frame shift added to 2 mm of point, in millimetres.
                point: [3.0, 0.0, 0.0],
                clearance_millimetres: 2.0,
            })
        );
    }

    #[test]
    fn a_volume_violation_is_still_reported_as_violation_not_certification() {
        let revision = Revision { id: "b-rep".into(), content_digest: Digest([5; 32]) };
        let mut evidence = signed_measurement(&revision, b"key");
        evidence.measurement.clearance = 4.0;
        evidence.measurement.violation = Some(Violation { point: [0.0, 0.0, 0.0], clearance: 4.0 });
        let verdict = verify(&profile(), b"key", &evidence);
        assert!(matches!(verdict, Verdict::SampledViolation(_)), "got {verdict:?}");
    }

    #[test]
    fn not_finite_numbers_are_indeterminate() {
        let revision = Revision { id: "b-rep".into(), content_digest: Digest([6; 32]) };
        let mut evidence = signed_measurement(&revision, b"key");
        evidence.measurement.clearance = f64::NAN;
        assert_eq!(verify(&profile(), b"key", &evidence), Verdict::Indeterminate { reason: Uncertain::NotFinite });
    }

    #[test]
    fn a_frame_the_verifier_cannot_convert_is_indeterminate() {
        let revision = Revision { id: "b-rep".into(), content_digest: Digest([7; 32]) };
        let mut evidence = signed_measurement(&revision, b"key");
        let skewed = Frame { basis: [[1.0, 1.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], ..Frame::IDENTITY };
        evidence.measurement.frame = skewed;
        evidence.measurement.violation = Some(Violation { point: [0.0; 3], clearance: 4.0 });
        assert_eq!(verify(&profile(), b"key", &evidence), Verdict::Indeterminate { reason: Uncertain::FrameUnconvertible });
    }

    /// Two independent producers measure the same mount profile: one exact B-rep candidate,
    /// one implicit field with its own error bound. The same shift is seen either way, and
    /// the field's wider error downgrades its pass, not its violation.
    struct ShiftedHoleBRep;

    struct ShiftedHoleField;

    impl Candidate for ShiftedHoleBRep {
        fn name(&self) -> &str {
            "b-rep producer"
        }

        fn measure(&self, _profile: &MountProfile) -> Measurement {
            Measurement {
                revision: Revision { id: "b-rep v3".into(), content_digest: Digest([8; 32]) },
                frame: Frame::IDENTITY,
                units: LengthUnit::Millimetre,
                // The shifted hole leaves 4.5 mm where 5.0 is required: exact faces.
                clearance: 4.5,
                violation: Some(Violation { point: [10.0, 0.0, 0.0], clearance: 4.5 }),
                error: 0.0,
                coverage: Coverage::Sampled { points: 12 },
            }
        }
    }

    impl Candidate for ShiftedHoleField {
        fn name(&self) -> &str {
            "field producer"
        }

        fn measure(&self, _profile: &MountProfile) -> Measurement {
            Measurement {
                revision: Revision { id: "field v7".into(), content_digest: Digest([9; 32]) },
                frame: Frame { origin: [0.0, 0.0, 0.0], ..Frame::IDENTITY },
                units: LengthUnit::Inch,
                // The same 4.5 mm, seen by a sampled field that owns 0.05 mm.
                clearance: 4.5 / 25.4,
                violation: Some(Violation { point: [10.0 / 25.4, 0.0, 0.0], clearance: 4.5 / 25.4 }),
                error: 0.05 / 25.4,
                coverage: Coverage::Sampled { points: 512 },
            }
        }
    }

    #[test]
    fn the_same_profile_replays_on_both_producers_and_agrees_on_the_violation() {
        let replayed = replay(&profile(), b"shared key", &[&ShiftedHoleBRep, &ShiftedHoleField]);
        assert_eq!(replayed.len(), 2);
        for report in replayed {
            let Verdict::SampledViolation(violation) = report.verdict else {
                panic!("{} should see the shifted hole: {:?}", report.candidate, report.verdict);
            };
            assert!((violation.clearance_millimetres - 4.5).abs() < 1e-9);
            assert!((violation.point[0] - 10.0).abs() < 1e-9);
        }
    }

    /// A pass that both producers can certify only with whole-volume coverage and a
    /// small-enough error; the field's sampled pass is indeterminate instead.
    struct ClearVolumeBRep;

    struct ClearVolumeField;

    impl Candidate for ClearVolumeBRep {
        fn name(&self) -> &str {
            "b-rep producer"
        }

        fn measure(&self, _profile: &MountProfile) -> Measurement {
            Measurement {
                revision: Revision { id: "b-rep v3".into(), content_digest: Digest([10; 32]) },
                frame: Frame::IDENTITY,
                units: LengthUnit::Millimetre,
                clearance: 6.0,
                violation: None,
                error: 0.0,
                coverage: Coverage::Volume,
            }
        }
    }

    impl Candidate for ClearVolumeField {
        fn name(&self) -> &str {
            "field producer"
        }

        fn measure(&self, _profile: &MountProfile) -> Measurement {
            Measurement {
                revision: Revision { id: "field v7".into(), content_digest: Digest([11; 32]) },
                frame: Frame::IDENTITY,
                units: LengthUnit::Metre,
                clearance: 0.006,
                violation: None,
                error: 0.0002,
                coverage: Coverage::Sampled { points: 4096 },
            }
        }
    }

    #[test]
    fn a_certified_volume_pass_is_not_confused_with_a_sampled_one() {
        let replayed = replay(&profile(), b"shared key", &[&ClearVolumeBRep, &ClearVolumeField]);
        assert_eq!(replayed[0].verdict, Verdict::Certified { clearance_millimetres: 6.0 });
        assert_eq!(replayed[1].verdict, Verdict::Indeterminate { reason: Uncertain::MissingCoverage });
    }
}
