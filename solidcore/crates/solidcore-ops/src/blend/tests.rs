//! The radius law's data checks (the kernel-calling cases are tests/blend.rs, their own test
//! binary: they hold the process kernel for seconds, which the session's own timing tests must
//! not wait behind).

use super::*;

#[test]
fn laws_are_checked_as_their_data() {
    assert!(law_ok(1, &[0.0, 0.0, 1.0, 1.0], &[1.0, 2.0]));
    assert!(!law_ok(1, &[0.0, 0.0, 1.0], &[1.0, 2.0]));
    assert!(!law_ok(1, &[0.0, 0.5, 1.0, 1.0], &[1.0, 2.0]));
    assert!(!law_ok(1, &[0.0, 0.0, 1.0, 1.0], &[-1.0, 2.0]));
    assert!(!law_ok(4, &[0.0; 7], &[1.0, 2.0]));
    assert!(law_pinches(1, &[0.0, 0.0, 0.5, 1.0, 1.0], &[1.0, 0.0, 1.0]));
    assert!(!law_pinches(1, &[0.0, 0.0, 1.0, 1.0], &[0.0, 1.0]));
    assert!(!law_pinches(
        2,
        &[0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0],
        &[1.0, 0.0, 1.0, 1.0]
    ));
    assert!(law_pinches(
        2,
        &[0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0],
        &[1.0, 1.0, 0.0, 1.0, 1.0]
    ));
}

/// The crease trim's refusal (a blend past its faces would crease the face that runs on
/// tangentially from a face it rolls on) names why: its rail leaves the face it rolls on.
#[test]
fn a_crease_across_a_tangent_edge_is_a_rail_leaving_its_face() {
    assert_eq!(
        room_reason(NoRoomReason::CreaseAcrossTangentEdge),
        Some(RoomReason::RailLeavesFace)
    );
}

/// A blend certificate that ran out of its work budget (the kernel's
/// `BlendFailure::NotCertified`) is the operation's own refusal, naming no size: neither a bare
/// status nor a fit.
#[test]
fn a_certificate_past_its_budget_is_refused_as_not_certified() {
    use solidcore::error::{Failure, Reason};
    let e = Failure::new(
        "blend::fillet_section::GnSectionFsg::certify",
        Reason::Blend(BlendFailure::NotCertified {
            halvings: 499,
            stations: 523,
        }),
    )
    .into_error();
    assert_eq!(e.sm_status(), Some(solidcore::error::SM_ERR));
    // the same refusal for a caller that runs the kernel's blend itself (SolidCraft's)
    assert_eq!(
        failure(&e),
        Some(Error::BlendNotCertified {
            halvings: 499,
            stations: 523
        })
    );
    assert_eq!(
        status(e),
        Error::BlendNotCertified {
            halvings: 499,
            stations: 523
        }
    );
}

/// A blend failure with status `SM_ERR` whose statement is the session's generic one.
fn not_built() -> SolidError {
    use solidcore::error::blend::BlendFailure;
    solidcore::error::Failure::new(
        "blend::fillet_executive::session::finish",
        BlendFailure::Failed("the fillet body is not built"),
    )
    .into_error()
}

/// An error info that noted `comment` with `code`.
fn noting(code: FilletErrorType, comment: &str) -> ErrorInfo<FilletObject> {
    ErrorInfo {
        code: code as i32,
        comment: comment.into(),
        ..ErrorInfo::default()
    }
}

/// A session's failure says what the session noted of the step that failed: two failures the
/// kernel states alike ("the fillet body is not built") are told apart by it.
#[test]
fn a_session_failure_says_what_the_session_noted() {
    let said = |info: &ErrorInfo<FilletObject>| {
        noted_failure(info, &not_built())
            .expect("a blend failure")
            .to_string()
    };
    // a step's own note, as the kernel words it
    assert_eq!(
        said(&noting(
            FilletErrorType::VertexProblem,
            "Fillet Corner Error: Corner Edge Computation Failure"
        )),
        "the blend failed (status 1001): the fillet body is not built: Fillet Corner Error: \
         Corner Edge Computation Failure"
    );
    assert_eq!(
        said(&noting(
            FilletErrorType::BadInt,
            "SmFilletEdge::CalcFilletIntFillet(): failure to calculate intersection of two \
             fillet surfaces"
        )),
        "the blend failed (status 1001): the fillet body is not built: \
         SmFilletEdge::CalcFilletIntFillet(): failure to calculate intersection of two fillet \
         surfaces"
    );
    // without the prefix that says only that the note is the fillet's
    assert_eq!(
        said(&noting(
            FilletErrorType::NotExact,
            "Fillet Error: a kept boss's wall continued down meets no round"
        )),
        "the blend failed (status 1001): the fillet body is not built: a kept boss's wall \
         continued down meets no round"
    );
    // a session that noted nothing, or said nothing of what it noted, adds nothing
    let plain = "the blend failed (status 1001): the fillet body is not built";
    assert_eq!(said(&ErrorInfo::default()), plain);
    assert_eq!(
        said(&noting(
            FilletErrorType::Ok,
            "Fillet Error: an earlier call's"
        )),
        plain
    );
    assert_eq!(
        said(&noting(FilletErrorType::EdgeProblem, "<no comment>\n")),
        plain
    );
    assert_eq!(said(&noting(FilletErrorType::EdgeProblem, "  ")), plain);
    // the class and the status are the failure's own, whatever was noted
    let info = noting(FilletErrorType::BadInt, "why");
    assert_eq!(
        noted_failure(&info, &not_built()),
        Some(Error::BlendFailed {
            class: solidcore::error::ErrorKind::Failed,
            status: 1001,
            phrase: "the fillet body is not built: why".to_owned(),
        })
    );
    // an error that is no blend failure is not one for the note
    let other = SolidError::invalid_input("test", "refused");
    assert_eq!(noted_failure(&info, &other), None);
    // a failure whose error info also names a location reports the failing edge point
    let mut located = noting(
        FilletErrorType::BadMerge,
        "Fillet Error: a blend past its faces does not sew into the body along its creases and rails",
    );
    located.location = Some(solidcore::Point3::new(-10.0, 2.5, 4.0));
    assert_eq!(
        said(&located),
        "the blend failed (status 1001): the fillet body is not built: a blend past its faces \
         does not sew into the body along its creases and rails, at the edge at (-10.000, 2.500, 4.000)"
    );
}

/// The sizes [`sized_by_building`] asks `builds` for, under which contract, where the blend
/// builds at the sizes `ok` accepts.
fn sizes_tried(
    asked: f64,
    estimate: f64,
    ok: impl Fn(f64) -> bool,
) -> (Option<f64>, Vec<(f64, Contract)>) {
    let mut asks = Vec::new();
    let named = sized_by_building(asked, estimate, |size, contract| {
        asks.push((size, contract));
        Ok(ok(size))
    })
    .unwrap();
    (named, asks)
}

/// A refusal of one size names the kernel's estimate, as the kernel gives it, where it builds,
/// at two blends: the estimate, cheaply, then proved.
#[test]
fn a_refusal_names_its_estimate_where_that_builds() {
    let (named, asks) = sizes_tried(85.355339, 24.99, |s| s <= 24.99);
    assert_eq!(named, Some(24.99));
    assert_eq!(
        asks,
        vec![(24.99, Contract::Closed), (24.99, Contract::Proved)]
    );
}

/// Where the estimate is refused the sizes go down by quarters from it until one builds, then
/// bisect between that and the smallest refused: never above the estimate (a size past both
/// faces can build again), at most [`SIZE_TRIES`] cheap blends and the proved one. Here the
/// blend builds below 20: 24.99 refused, 6.24 (a quarter, to three significant digits rounded
/// down) built, then halfway up 15.6, 20.2 (refused), 17.9, 19 (built); 19 is named.
#[test]
fn a_refused_estimate_is_bisected_down_never_up() {
    let (named, asks) = sizes_tried(85.355339, 24.99, |s| s < 20.0 || s > 40.0);
    let tried: Vec<f64> = asks.iter().map(|(s, _)| *s).collect();
    assert_eq!(
        tried,
        vec![24.99, 6.24, 15.6, 20.2, 17.9, 19.0, 19.0],
        "{asks:?}"
    );
    assert_eq!(
        asks.iter().filter(|(_, c)| *c == Contract::Closed).count(),
        SIZE_TRIES
    );
    assert_eq!(asks.last(), Some(&(19.0, Contract::Proved)));
    assert_eq!(named, Some(19.0));
    assert!(tried.iter().all(|s| *s <= 24.99));
}

/// No size tried builds: none is named, after [`SIZE_TRIES`] cheap blends and no proved one.
/// Without an estimate below the size asked the search starts a quarter down from it.
#[test]
fn a_refusal_where_nothing_tried_builds_names_none() {
    let (named, asks) = sizes_tried(1000.0, 1000.0, |_| false);
    let tried: Vec<f64> = asks.iter().map(|(s, _)| *s).collect();
    assert_eq!(named, None);
    assert_eq!(
        tried,
        vec![250.0, 62.5, 15.6, 3.9, 0.975, 0.243],
        "{asks:?}"
    );
    assert!(asks.iter().all(|(_, c)| *c == Contract::Closed));
}

/// The size named is built proved: one that builds cheaply but fails proved is not named.
#[test]
fn a_size_that_fails_proved_is_not_named() {
    let mut asks = Vec::new();
    let named = sized_by_building(10.0, 5.0, |size, contract| {
        asks.push((size, contract));
        Ok(contract == Contract::Closed)
    })
    .unwrap();
    assert_eq!(named, None);
    assert_eq!(asks, vec![(5.0, Contract::Closed), (5.0, Contract::Proved)]);
}

/// Where both the mitre and Auto's turns are refused, `Turn::MitreFirst` reports the size
/// refusal whose largest fit is larger (the larger size one of the two turn rules says fits),
/// and the mitre's refusal otherwise.
#[test]
fn mitre_first_reports_the_larger_fit_of_two_size_refusals() {
    let too_large = |size: f64| Error::TooLarge {
        size,
        kind: FitKind::Radius,
        at: None,
        face: None,
        why: None,
        builds: false,
    };
    assert_eq!(larger_fit(too_large(1.5), too_large(2.5)), too_large(2.5));
    assert_eq!(larger_fit(too_large(2.5), too_large(1.5)), too_large(2.5));
    assert_eq!(larger_fit(too_large(2.0), Error::NoRoom), too_large(2.0));
    assert_eq!(larger_fit(Error::NoRoom, too_large(2.0)), Error::NoRoom);
}
