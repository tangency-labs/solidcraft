//! The tests of `error::blend` that build blends: they run above the blend layer.

use crate::blend::fillet_executive::session::OfFilletObject;
use crate::error::blend::*;
use crate::error::Failure;
use crate::{EntityRef, SolidError};

fn target_edge(i: u32) -> crate::error::TargetEdge {
    use crate::blend::fillet_classification::FilletBody;
    use crate::blend::fillet_executive::session::FilletObject;
    let object = FilletObject::Topology(
        FilletBody::Target,
        EntityRef::Edge(crate::topology::EdgeId::from_index(i)),
    );
    crate::error::TargetEdge::of_fillet_object(&object).unwrap()
}

#[test]
fn only_topology_of_the_target_body_is_a_site() {
    use crate::blend::fillet_classification::FilletBody;
    use crate::blend::fillet_executive::session::FilletObject;
    use crate::error::{TargetEdge, TargetFace, TargetVertex};
    let e = EntityRef::Edge(crate::topology::EdgeId::from_index(3));
    let f = EntityRef::Face(crate::topology::FaceId::from_index(5));
    let v = EntityRef::Vertex(crate::topology::VertexId::from_index(7));
    let t = |entity| FilletObject::Topology(FilletBody::Target, entity);
    assert_eq!(target_edge(3).id().index(), 3);
    assert_eq!(TargetFace::of_fillet_object(&t(f)).unwrap().id().index(), 5);
    assert_eq!(
        TargetVertex::of_fillet_object(&t(v)).unwrap().id().index(),
        7
    );
    assert_eq!(TargetEdge::of_fillet_object(&t(f)), None);
    for body in [FilletBody::Pseudo, FilletBody::SecondBase] {
        assert_eq!(
            TargetEdge::of_fillet_object(&FilletObject::Topology(body, e)),
            None
        );
    }
    assert_eq!(TargetEdge::of_fillet_object(&FilletObject::Executive), None);
}

#[test]
fn typed_causes_are_worded_from_their_numbers() {
    use crate::error::blend::NoRoomReason as R;
    let station = SolidError::blend(
        "blend::op",
        BlendFailure::StationDidNotConverge {
            s: 0.42,
            residual: Some(3e-6),
            tolerance: 1e-9,
            step: Some(0.0001),
            iterations: Some(50),
        },
    );
    assert_eq!(
        station.to_string(),
        "blend::op: station_did_not_converge: the station at s = 0.42 did not converge: residual 0.000003 > 0.000000001 after 50 iterations (last step 0.0001)"
    );
    // a solve that reports only whether it converged (#15256's skin check)
    let unreported = SolidError::blend(
        "blend::op",
        BlendFailure::StationDidNotConverge {
            s: 0.5,
            residual: None,
            tolerance: 1e-9,
            step: None,
            iterations: None,
        },
    );
    assert_eq!(
        unreported.to_string(),
        "blend::op: station_did_not_converge: the station at s = 0.5 did not converge: residual unreported > 0.000000001 after unreported iterations (last step unreported)"
    );
    assert_eq!(
        SolidError::blend("blend::op", BlendFailure::NoRoom(R::OverflowWithRollover)).to_string(),
        "blend::op: cliff_overflow_refused: OverflowWithRollover"
    );
    assert_eq!(
        SolidError::blend("blend::op", BlendFailure::TrimLoopOpen).to_string(),
        "blend::op: trim_leaks: the trim loop is open"
    );
    assert_eq!(
        SolidError::blend("blend::op", BlendFailure::StageFailed).to_string(),
        "blend::op: stage_failed"
    );
    // the site and the fit, when known, follow the cause
    let sited = Failure::new("blend::op", BlendFailure::NoRoom(R::BallDoesNotFit))
        .or_at(crate::error::Site::edge(target_edge(4)))
        .with_fit(crate::error::Fit::closed(
            2.5,
            crate::error::FitMeasure::Radius,
            crate::error::Bound::AtMost,
            Some(target_edge(4)),
        ))
        .into_error();
    assert_eq!(
        sited.to_string(),
        "blend::op: ball_does_not_fit: BallDoesNotFit at edge 4; the radius that builds is 2.5"
    );
    assert_eq!(sited.fit().map(|f| f.size), Some(2.5));
    assert!(sited.sized());
}

/// A refusing check that finds no size builds gives no fit: a fit's size is finite and
/// positive (`docs/rfcs/0024-error-model.md` §5.4). The weld bead's leg check finds no leg
/// that builds on a face narrower than the smallest leg the body builds; its failure keeps its
/// class and its message, and has no remedy: no size builds, and the kind names nothing else
/// to change. A size that is not finite names no size either.
#[test]
fn a_fit_that_names_no_size_is_no_fit() {
    use crate::error::blend::NoRoomReason as R;
    use crate::error::{Bound, Fit, FitMeasure};
    for size in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        let e = Failure::new("blend::op", BlendFailure::NoRoom(R::LegPastFace))
            .with_fit(Fit::closed(
                size,
                FitMeasure::Leg,
                Bound::AtMost,
                Some(target_edge(4)),
            ))
            .into_error();
        assert_eq!(e.fit(), None, "{size}");
        assert_eq!(e.none_builds(), Some(FitMeasure::Leg), "{size}");
        assert!(e.sized(), "{size}");
        assert_eq!(e.failure().and_then(Failure::remedy), None, "{size}");
    }
    let none = Failure::new("blend::op", BlendFailure::NoRoom(R::LegPastFace))
        .with_fit(Fit::closed(0.0, FitMeasure::Leg, Bound::AtMost, None))
        .into_error();
    assert!(
        none.to_string().ends_with("; the leg that builds is 0"),
        "{none}"
    );
    // a stage failure kept over it has its remedy, as over any refusal
    let stage = Failure::new("blend::op", BlendFailure::StageFailed).caused_by(none.clone());
    assert_eq!(stage.remedy(), None);
    // a fit that names a size, set after, replaces it
    let Some(mut failure) = none.failure().cloned() else {
        panic!("{none:?}")
    };
    let fit = Fit::closed(2.0, FitMeasure::Leg, Bound::AtMost, None);
    failure.set_fit(fit);
    assert_eq!((failure.fit, failure.none_builds), (Some(fit), None));
}

#[test]
fn or_at_fills_empty_slots_and_never_changes_an_outcome() {
    use crate::error::Site;
    let edge = EntityRef::Edge(crate::topology::EdgeId::from_index(9));
    let point = crate::math::Point3::new(1.0, 2.0, 3.0);
    let at_edge = Site::edge(target_edge(1));
    let e = SolidError::blend("blend::op", BlendFailure::StageFailed)
        .or_at(at_edge)
        .or_at(Site::edge(target_edge(2)).or(Site::point(point)));
    let site = e.site().copied().unwrap();
    assert_eq!(site.edge, Some(target_edge(1)), "a set slot is kept");
    assert_eq!(site.at, Some(point), "an empty slot is filled");
    assert_eq!(
        e.to_string(),
        "blend::op: stage_failed at edge 1, (1, 2, 3)"
    );
    // errors without a record are returned as they are
    assert_eq!(
        SolidError::sm_err("blend::op").or_at(at_edge),
        SolidError::sm_err("blend::op")
    );
    // the decisions that read a failure's entity read the untyped entity, which `or_at`
    // never writes
    let open_base = |entity| {
        let failure = BlendFailure::KeptFeatureLeavesBaseOpen;
        match entity {
            Some(at) => SolidError::blend_at("blend::feature_executive", failure, at),
            None => SolidError::blend("blend::feature_executive", failure),
        }
    };
    for entity in [None, Some(edge)] {
        let e = open_base(entity);
        let filled = e.clone().or_at(at_edge.or(Site::point(point)));
        assert_eq!(filled.entity(), e.entity());
        assert_eq!(filled.upstream_status(), e.upstream_status());
        assert_eq!(filled.kind(), e.kind());
        assert_eq!(
            crate::blend::feature_executive::is_open_base_refusal(&filled),
            crate::blend::feature_executive::is_open_base_refusal(&e)
        );
    }
    assert!(crate::blend::feature_executive::is_open_base_refusal(
        &open_base(Some(edge))
    ));
    assert!(!crate::blend::feature_executive::is_open_base_refusal(
        &open_base(None)
    ));
}
