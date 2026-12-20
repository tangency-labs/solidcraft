//! The verifier: it judges a producer's evidence against the mount profile, and replays
//! the same profile on candidates from independent producers. It never runs authoring
//! code, and its answers say what was actually established (#35417):
//!
//! - a pass with whole-volume coverage is a [`Verdict::Certified`] measurement;
//! - a violation is a [`Verdict::Violation`], named with the point it was found at, in the
//!   profile's frame and millimetres — whether it was found by sampling or by a
//!   whole-volume query, a violation is never a certification of the rest of the volume;
//! - evidence whose profile digest is not the profile being replayed is
//!   [`Verdict::Rejected`] as stale, so an old report cannot ride along;
//! - evidence whose signature does not match its revision, or whose report and measurement
//!   disagree about the revision, is [`Verdict::Rejected`] with the reason; the rejection
//!   never carries the verifier's own key-derived material, so forwarding a rejection
//!   cannot disclose authentication values;
//! - a pass claim without the coverage to back it, with a method error outside the
//!   profile's budget, with an error budget that swallows the margin, with unusable
//!   numbers, with an inconsistent report or with an unconvertible frame is
//!   [`Verdict::Indeterminate`], with the reason.
//!
//! What the verifier cannot establish is noted rather than hidden: it receives a
//! measurement of a revision, not the candidate's bytes, so "the measurement was taken
//! against this profile" is trusted to the producer whose signature is checked, while
//! everything the verifier can check itself (the digest the evidence names, the two
//! revisions agreeing, the numbers, frames, budgets and coverage) is checked.

use crate::{Candidate, Coverage, Measurement, MountProfile, Revision};

/// A piece of evidence a producer hands the verifier: one measurement of one revision,
/// signed, and bound to one mount profile by its digest.
#[derive(Clone, Debug, PartialEq)]
pub struct Evidence {
    /// The producer's name, for the report.
    pub producer: String,
    /// The revision the evidence claims to be about.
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
    /// The measurement visited nothing, or less than a certification needs: a sampled pass
    /// is never a certification, whatever the profile asks for.
    MissingCoverage,
    /// The method's error bound is outside the profile's budget, or leaves no margin over
    /// the required clearance: the pass could be an artefact of the method.
    ErrorExceedsMargin,
    /// The measurement's numbers, the profile's requirement or a converted violation point
    /// is not a usable value (`NaN` or an infinity).
    NotFinite,
    /// The measurement was taken in a frame the verifier cannot convert to the profile's.
    FrameUnconvertible,
    /// The report contradicts itself: the claimed violation's clearance is not below the
    /// profile's requirement.
    InconsistentReport,
}

/// Why evidence is refused outright. No rejection carries the verifier's expected
/// signature or other key-derived material, so a rejection can be forwarded without
/// disclosing authentication values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Rejection {
    /// The evidence's profile digest is not the digest of the profile being replayed.
    StaleEvidence { reported: String, replayed: String },
    /// The signature does not match the revision it is filed under.
    ForgedClaim { found: String },
    /// The evidence and its measurement disagree about which revision was measured.
    MismatchedRevision { evidence: String, measurement: String },
}

/// What the verifier establishes about one candidate against one mount profile.
#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    /// Every point of the volume is accounted for and clears the requirement: a
    /// certification, not a sample. Only a whole-volume measurement gets here.
    Certified { clearance_millimetres: f64 },
    /// A violation: real at the point measured, but nothing is claimed about the rest of
    /// the volume, whether the measurement was sampled or whole-volume.
    Violation(ViolationReport),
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
/// The order of the checks matters: authenticity first (a forged or inconsistent report is
/// refused whatever it claims), then freshness against the profile being replayed, then
/// the numbers, frames and coverage of the measurement itself. Coverage is checked before
/// the error budget, so a claim with no coverage is indeterminate rather than accidentally
/// certified by a zero error.
pub fn verify(profile: &MountProfile, key: &[u8], evidence: &Evidence) -> Verdict {
    // Authenticity: the signature must match the revision it is filed under.
    if evidence.revision.signature(key) != evidence.signature {
        return Verdict::Rejected { reason: Rejection::ForgedClaim { found: evidence.signature.to_hex() } };
    }
    // Consistency: the evidence and its measurement must name the same revision.
    if evidence.revision != evidence.measurement.revision {
        return Verdict::Rejected {
            reason: Rejection::MismatchedRevision { evidence: evidence.revision.id.clone(), measurement: evidence.measurement.revision.id.clone() },
        };
    }
    // Freshness: the evidence must have been taken against the profile being replayed.
    let replayed = profile.digest();
    if evidence.profile_digest != replayed {
        return Verdict::Rejected { reason: Rejection::StaleEvidence { reported: evidence.profile_digest.to_hex(), replayed: replayed.to_hex() } };
    }

    let m = &evidence.measurement;
    let clearance = m.clearance_millimetres();
    let error = m.error_millimetres();
    let required = profile.required_clearance_millimetres();
    if !clearance.is_finite() || !error.is_finite() || !required.is_finite() || !profile.budget.is_finite() {
        return Verdict::Indeterminate { reason: Uncertain::NotFinite };
    }

    // Frames are validated for pass and violation claims alike: an unconvertible frame is
    // indeterminate whatever the measurement claims.
    let angular_budget = profile.budget.angular_degrees;
    if !m.frame.is_orthonormal(angular_budget) || !profile.frame.is_orthonormal(angular_budget) {
        return Verdict::Indeterminate { reason: Uncertain::FrameUnconvertible };
    }

    // The violation, if any, is reported in the profile's frame and millimetres.
    let violation = match &m.violation {
        Some(v) => {
            // The point is in the measurement's units first, then its frame: both converted
            // before the report, so the answer is in the profile's frame and millimetres.
            let scale = m.units.scale_to_millimetres();
            let point_in_millimetres = [v.point[0] * scale, v.point[1] * scale, v.point[2] * scale];
            let point = match m.frame.convert_point(point_in_millimetres, profile.frame, angular_budget) {
                Some(point) if point.iter().all(|c| c.is_finite()) => point,
                Some(_) => return Verdict::Indeterminate { reason: Uncertain::NotFinite },
                None => return Verdict::Indeterminate { reason: Uncertain::FrameUnconvertible },
            };
            let clearance_millimetres = v.clearance * scale;
            if !clearance_millimetres.is_finite() {
                return Verdict::Indeterminate { reason: Uncertain::NotFinite };
            }
            // A report whose violation is not below the requirement contradicts itself.
            if !(clearance_millimetres < required) {
                return Verdict::Indeterminate { reason: Uncertain::InconsistentReport };
            }
            Some(ViolationReport { point, clearance_millimetres })
        }
        None => None,
    };

    // Coverage: a sampled pass is never a certification, whatever the profile asks for,
    // and a measurement that visited nothing is no answer at all.
    match m.coverage {
        Coverage::Sampled { points: 0 } => {
            return Verdict::Indeterminate { reason: Uncertain::MissingCoverage };
        }
        Coverage::Sampled { .. } => {
            return match violation {
                Some(report) => Verdict::Violation(report),
                None => Verdict::Indeterminate { reason: Uncertain::MissingCoverage },
            };
        }
        Coverage::Volume => {}
    }

    // Eligibility: the method's own error bound may not exceed the profile's budget.
    if error > profile.budget.distance_millimetres {
        return match violation {
            Some(report) => Verdict::Violation(report),
            None => Verdict::Indeterminate { reason: Uncertain::ErrorExceedsMargin },
        };
    }

    // Margin: the error bound may not swallow what is left over the requirement.
    if clearance - error < required {
        return match violation {
            Some(report) => Verdict::Violation(report),
            None => Verdict::Indeterminate { reason: Uncertain::ErrorExceedsMargin },
        };
    }

    match violation {
        Some(report) => Verdict::Violation(report),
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

    fn revision(id: &str) -> Revision {
        Revision { id: id.into(), content_digest: Digest([1; 32]) }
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
        let r = revision("b-rep");
        let verdict = verify(&profile(), b"key", &signed_measurement(&r, b"key"));
        assert_eq!(verdict, Verdict::Certified { clearance_millimetres: 6.0 });
    }

    #[test]
    fn a_forged_signature_is_refused_whoever_claims_what() {
        let r = revision("b-rep");
        let mut evidence = signed_measurement(&r, b"key");
        // The claim says a generous pass, but no key signed it.
        evidence.measurement.clearance = 100.0;
        evidence.signature = Digest([9; 32]);
        let verdict = verify(&profile(), b"key", &evidence);
        assert_eq!(verdict, Verdict::Rejected { reason: Rejection::ForgedClaim { found: Digest([9; 32]).to_hex() } });
        // The rejection carries no key-derived material.
        assert!(!format!("{verdict:?}").contains(&r.signature(b"key").to_hex()));
    }

    #[test]
    fn evidence_and_measurement_must_agree_on_the_revision() {
        // The evidence is re-signed for the revision it claims, so the mismatch the
        // verifier finds is between the evidence and the measurement, not the signature.
        let claimed = revision("field");
        let evidence = signed_measurement(&revision("b-rep"), b"key");
        let mut inconsistent = Evidence {
            producer: "test".into(),
            signature: claimed.signature(b"key"),
            profile_digest: profile().digest(),
            revision: claimed.clone(),
            measurement: evidence.measurement,
        };
        inconsistent.measurement.revision = revision("b-rep");
        let verdict = verify(&profile(), b"key", &inconsistent);
        assert_eq!(verdict, Verdict::Rejected { reason: Rejection::MismatchedRevision { evidence: "field".into(), measurement: "b-rep".into() } });
    }

    #[test]
    fn evidence_from_an_older_profile_is_stale() {
        let r = revision("b-rep");
        let mut evidence = signed_measurement(&r, b"key");
        let mut older = profile();
        older.required_clearance = 4.0;
        evidence.profile_digest = older.digest();
        let verdict = verify(&profile(), b"key", &evidence);
        assert!(matches!(verdict, Verdict::Rejected { reason: Rejection::StaleEvidence { .. } }), "expected a stale rejection, got {verdict:?}");
    }

    #[test]
    fn a_pass_without_coverage_is_indeterminate_not_certified() {
        let r = revision("mesh");
        let mut evidence = signed_measurement(&r, b"key");
        evidence.measurement.coverage = Coverage::Sampled { points: 0 };
        assert_eq!(verify(&profile(), b"key", &evidence), Verdict::Indeterminate { reason: Uncertain::MissingCoverage });
        // Even a sampled profile gets no certification from a sampled pass.
        let mut sampled = profile();
        sampled.coverage = Coverage::Sampled { points: 1 };
        evidence.profile_digest = sampled.digest();
        evidence.measurement.coverage = Coverage::Sampled { points: 400 };
        assert_eq!(verify(&sampled, b"key", &evidence), Verdict::Indeterminate { reason: Uncertain::MissingCoverage });
    }

    #[test]
    fn a_method_error_outside_the_profile_budget_is_not_eligible() {
        let r = revision("mesh");
        let mut evidence = signed_measurement(&r, b"key");
        // The method owns 1.5 mm while the profile allows 0.01 mm: refused before the margin.
        evidence.measurement.error = 1.5;
        assert_eq!(verify(&profile(), b"key", &evidence), Verdict::Indeterminate { reason: Uncertain::ErrorExceedsMargin });
        // Within the budget but swallowing the margin is indeterminate too.
        let mut wider = profile();
        wider.budget = ErrorBudget { distance_millimetres: 2.0, angular_degrees: 0.1 };
        evidence.profile_digest = wider.digest();
        evidence.measurement.error = 1.5;
        assert_eq!(verify(&wider, b"key", &evidence), Verdict::Indeterminate { reason: Uncertain::ErrorExceedsMargin });
        // An error that leaves exactly the requirement as the worst case still passes.
        evidence.measurement.error = 1.0;
        assert_eq!(verify(&wider, b"key", &evidence), Verdict::Certified { clearance_millimetres: 6.0 });
    }

    #[test]
    fn a_nan_requirement_is_indeterminate_not_certified() {
        let r = revision("b-rep");
        let mut evidence = signed_measurement(&r, b"key");
        let mut unusable = profile();
        unusable.required_clearance = f64::NAN;
        evidence.profile_digest = unusable.digest();
        assert_eq!(verify(&unusable, b"key", &evidence), Verdict::Indeterminate { reason: Uncertain::NotFinite });
    }

    #[test]
    fn a_sampled_violation_is_reported_in_the_profiles_frame_and_units() {
        let r = revision("field");
        let mut evidence = signed_measurement(&r, b"key");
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
            Verdict::Violation(ViolationReport {
                // 1 mm of frame shift added to 2 mm of point, in millimetres.
                point: [3.0, 0.0, 0.0],
                clearance_millimetres: 2.0,
            })
        );
    }

    #[test]
    fn a_violation_in_a_rotated_frame_is_reported_at_the_profiles_location() {
        let r = revision("b-rep");
        let mut evidence = signed_measurement(&r, b"key");
        // The producer's x axis is the profile's y axis.
        let turned = Frame { origin: [0.0; 3], basis: [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]] };
        evidence.measurement.frame = turned;
        evidence.measurement.violation = Some(Violation { point: [2.0, 0.0, 0.0], clearance: 4.0 });
        assert_eq!(verify(&profile(), b"key", &evidence), Verdict::Violation(ViolationReport { point: [0.0, 2.0, 0.0], clearance_millimetres: 4.0 }));
    }

    #[test]
    fn a_report_whose_violation_meets_the_requirement_contradicts_itself() {
        let r = revision("b-rep");
        let mut evidence = signed_measurement(&r, b"key");
        evidence.measurement.clearance = 6.0;
        evidence.measurement.violation = Some(Violation { point: [0.0; 3], clearance: 6.0 });
        assert_eq!(verify(&profile(), b"key", &evidence), Verdict::Indeterminate { reason: Uncertain::InconsistentReport });
    }

    #[test]
    fn a_volume_violation_is_still_a_violation_not_a_certification() {
        let r = revision("b-rep");
        let mut evidence = signed_measurement(&r, b"key");
        evidence.measurement.clearance = 4.0;
        evidence.measurement.violation = Some(Violation { point: [0.0, 0.0, 0.0], clearance: 4.0 });
        let verdict = verify(&profile(), b"key", &evidence);
        assert!(matches!(verdict, Verdict::Violation(_)), "got {verdict:?}");
    }

    #[test]
    fn not_finite_numbers_are_indeterminate() {
        let r = revision("b-rep");
        let mut evidence = signed_measurement(&r, b"key");
        evidence.measurement.clearance = f64::NAN;
        assert_eq!(verify(&profile(), b"key", &evidence), Verdict::Indeterminate { reason: Uncertain::NotFinite });
    }

    #[test]
    fn an_unconvertible_frame_is_indeterminate_for_pass_claims_too() {
        let r = revision("b-rep");
        let mut evidence = signed_measurement(&r, b"key");
        let skewed = Frame { basis: [[1.0, 1.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], ..Frame::IDENTITY };
        evidence.measurement.frame = skewed;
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
            let Verdict::Violation(violation) = report.verdict else {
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
