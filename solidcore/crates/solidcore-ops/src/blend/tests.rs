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

/// A refused variable round beside a curved face is built again with its run-on stopped per end
/// only where that can give another answer: with its proofs on, or where the trace noted a place
/// the two differ at (none here).
#[test]
fn a_round_the_run_on_does_not_change_is_not_built_twice() {
    let tries = |certify: bool, beside_curved: bool| {
        let tries = std::cell::Cell::new(0);
        let made: Result<()> = crate::session::certifying(certify, || {
            held_run_on_first(|_, curved, _| {
                tries.set(tries.get() + 1);
                curved.set(beside_curved);
                Err(Error::NotSolid)
            })
        });
        assert_eq!(made.unwrap_err(), Error::NotSolid);
        tries.get()
    };
    assert_eq!(tries(false, true), 1);
    assert_eq!(tries(true, true), 2);
    assert_eq!(tries(true, false), 1);
}

/// A first try whose first session stopped at a tolerance the check refuses is followed by the one
/// held inside the limit, which is the answer where it builds; else the tries are those there were.
#[test]
fn a_first_try_stopped_at_its_tolerance_is_held_inside_the_check() {
    let invalid = Error::NotSolidBecause(crate::SolidTest::PointersInvalid);
    let tries = |builds: Option<usize>| {
        let seen = std::cell::RefCell::new(Vec::new());
        let made = tight_then_looser(|| {
            seen.borrow_mut().push(tolerance_try());
            let first = FIRST_SESSION.with(std::cell::Cell::get);
            if matches!(first, FirstSession::Is(_)) {
                FIRST_SESSION.with(|c| c.set(FirstSession::Stopped));
                return Err(Error::Cancelled);
            }
            if builds == Some(seen.borrow().len()) {
                return Ok(());
            }
            Err(invalid.clone())
        });
        assert_eq!(
            made,
            builds.map_or_else(|| Err(invalid.clone()), |_| Ok(()))
        );
        seen.into_inner()
    };
    let (first, looser) = (ToleranceTry::First, ToleranceTry::Looser);
    assert_eq!(tries(Some(2)), [first, first]);
    assert_eq!(tries(Some(3)), [first, first, first]);
    assert_eq!(tries(None), [first, first, first, looser]);
}

/// A blend is built with its rounds' stations that are one point made one ahead of the first try,
/// which is the answer where a rail keeps some and it builds, and is the first try itself where no
/// round has any. Where none is kept it stops, and they are made one second, only where the check
/// refused the first try for a span that is a point; where it was refused it is not made again. The
/// tries after are those there were, with the first refusal.
#[test]
fn stations_that_are_one_point_are_joined_ahead_and_only_where_kept() {
    let invalid = Error::NotSolidBecause(crate::SolidTest::Invalid);
    let tries = |noted: Option<bool>, finding: &str, builds: Option<usize>| {
        let seen = std::cell::RefCell::new(Vec::new());
        let made = or_with_trace_ends_closed(|| {
            tight_then_looser(|| {
                seen.borrow_mut()
                    .push((tolerance_try(), point_runs_joined()));
                let ahead = seen.borrow().len() == 1;
                if let Some(kept) = noted {
                    note_point_run(kept);
                    if ahead && !kept {
                        return Err(Error::Cancelled);
                    }
                }
                if builds == Some(seen.borrow().len()) {
                    return Ok(());
                }
                crate::session::keep_findings(&[finding.to_string()]);
                Err(invalid.clone())
            })
        });
        assert_eq!(
            made,
            builds.map_or_else(|| Err(invalid.clone()), |_| Ok(()))
        );
        seen.into_inner()
    };
    let (first, joined, looser) = (
        (ToleranceTry::First, false),
        (ToleranceTry::First, true),
        (ToleranceTry::Looser, false),
    );
    let pole = "SmBSplineCurve::Test #15 Bad Repeated CPts";
    let other = "SmBSplineCurve::Test #14";
    // (ahead of the first try, or that try itself, the stations are made one where there are any)
    assert_eq!(tries(None, pole, Some(1)), [joined]);
    assert_eq!(tries(None, pole, None), [joined, looser]);
    let kept = Some(true);
    assert_eq!(tries(kept, pole, Some(1)), [joined]);
    assert_eq!(tries(kept, pole, Some(2)), [joined, first]);
    assert_eq!(tries(kept, pole, None), [joined, first, looser]);
    let cut_off = Some(false);
    assert_eq!(tries(cut_off, pole, Some(2)), [joined, first]);
    assert_eq!(tries(cut_off, pole, Some(3)), [joined, first, joined]);
    assert_eq!(tries(cut_off, pole, None), [joined, first, joined, looser]);
    assert_eq!(tries(cut_off, other, None), [joined, first, looser]);
}

/// A face with all its edges rounded is taken out only where the round can swallow it: not a
/// box's top, which a ball larger than the round's rests on, and no copy of the part is healed.
#[test]
fn a_face_the_ball_rests_on_is_not_taken_out() {
    let b = crate::make_box([0.0; 3], [10.0, 20.0, 5.0]).unwrap();
    let (_, order) = b.to_record().unwrap();
    let faces: Vec<usize> = (0..order.faces.len()).collect();
    assert!(consume::a_ball_rests_on_one(&b, &order, &faces, 1.0).unwrap());
    // a ball as high as the box touches the far face too: no room in it for a larger one
    assert!(!consume::a_ball_rests_on_one(&b, &order, &faces, 10.0).unwrap());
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
        below: None,
    };
    assert_eq!(larger_fit(too_large(1.5), too_large(2.5)), too_large(2.5));
    assert_eq!(larger_fit(too_large(2.5), too_large(1.5)), too_large(2.5));
    assert_eq!(larger_fit(too_large(2.0), Error::NoRoom), too_large(2.0));
    assert_eq!(larger_fit(Error::NoRoom, too_large(2.0)), Error::NoRoom);
}

/// solidcore#3370: a blend's result that fails the validity check at level 2 (here a corner
/// moved 0.1 mm along each axis, off the three faces and edges it ends) is refused where the
/// blend's input passes the check, naming the part that fails (the pointer check, which a vertex
/// off its edges fails). A result that passes is kept, and so is the result of an input the
/// result is not held to: one that already fails the check, one the check cannot run on (no
/// naming scheme), and a sheet.
#[test]
fn a_result_failing_the_validity_check_is_refused_where_the_input_passes_it() {
    use solidcore::primitive::api_primitives::{create_box, create_plane};
    use solidcore::topology::brep::validation::{check_brep, CheckLevel};
    use solidcore::topology::brep::SolidTest;
    use solidcore::topology::NamingScheme;
    let boxed = |k: &mut Kernel| create_box(k, Vec3::ZERO, 10.0, 10.0, 10.0).unwrap();
    let moved = |k: &mut Kernel| {
        let mut b = boxed(k);
        let v = b.vertex_list()[0];
        b.vertex_mut(v).unwrap().point += Vec3::new(0.1, 0.1, 0.1);
        b
    };
    let mut k = Kernel::default();
    let mut input = boxed(&mut k);
    assert!(check_brep(&mut k, &mut input, CheckLevel::Level2)
        .unwrap()
        .is_valid());
    let expect = blend_expect(&mut k, &mut input, Contract::Closed).unwrap();

    let mut made = moved(&mut k);
    assert!(!check_brep(&mut k, &mut made, CheckLevel::Level2)
        .unwrap()
        .is_valid());
    assert_eq!(
        done(&mut k, &mut made, expect, Contract::Closed).unwrap(),
        Err(Error::NotSolidBecause(SolidTest::PointersInvalid))
    );

    let mut made = boxed(&mut k);
    assert_eq!(
        done(&mut k, &mut made, expect, Contract::Closed).unwrap(),
        Ok(())
    );

    let mut input = moved(&mut k);
    let expect = blend_expect(&mut k, &mut input, Contract::Closed).unwrap();
    let mut made = moved(&mut k);
    assert_eq!(
        done(&mut k, &mut made, expect, Contract::Closed).unwrap(),
        Ok(())
    );

    // the check cannot run on an input that records no naming scheme: the blend goes on,
    // its result held to nothing more than before
    let mut input = boxed(&mut k);
    input.set_naming(NamingScheme::Unknown);
    let expect = blend_expect(&mut k, &mut input, Contract::Closed).unwrap();
    let mut made = moved(&mut k);
    assert_eq!(
        done(&mut k, &mut made, expect, Contract::Closed).unwrap(),
        Ok(())
    );

    // a sheet's result is not held to it
    let mut input = create_plane(&mut k, Vec3::ZERO, 10.0, 10.0).unwrap();
    assert!(check_brep(&mut k, &mut input, CheckLevel::Level2)
        .unwrap()
        .is_valid());
    let expect = blend_expect(&mut k, &mut input, Contract::Closed).unwrap();
    let mut made = moved(&mut k);
    assert_eq!(
        done(&mut k, &mut made, expect, Contract::Closed).unwrap(),
        Ok(())
    );
}

/// solidcore#3370: a Roll-over's result under `Contract::Closed` is held to its input's
/// validity even where the input is not proved a solid facing out. A box with its material
/// outside passes the validity check at level 2 and is a closed manifold, but its volume is
/// proved negative, so the Roll-over's own expectation ([`proved_as_given`]) asks no proof of
/// the result; a result that fails the check is still refused, and one that passes is kept.
#[test]
fn a_roll_over_result_is_held_to_the_check_where_its_input_is_not_proved_outward() {
    use solidcore::primitive::api_primitives::create_box;
    use solidcore::topology::brep::p1::regions;
    use solidcore::topology::brep::validation::{check_brep, CheckLevel};
    use solidcore::topology::brep::{is_outward_solid, SolidTest};
    let boxed = |k: &mut Kernel| create_box(k, Vec3::ZERO, 10.0, 10.0, 10.0).unwrap();
    let mut k = Kernel::default();
    let mut input = boxed(&mut k);
    for r in regions(&input, None).unwrap() {
        let g = input.region_mut(r).unwrap();
        g.is_void = 1 - g.is_void;
    }
    assert!(check_brep(&mut k, &mut input, CheckLevel::Level2)
        .unwrap()
        .is_valid());
    let mut copy = brep_copy(&mut k, &input).unwrap();
    assert!(!is_outward_solid(&mut k, &mut copy).unwrap());
    let expect = blend_expect(&mut k, &mut input, Contract::Closed).unwrap();
    let proved = proved_as_given(&mut k, &input, expect, Contract::Closed).unwrap();

    let mut made = boxed(&mut k);
    let v = made.vertex_list()[0];
    made.vertex_mut(v).unwrap().point += Vec3::new(0.1, 0.1, 0.1);
    assert_eq!(
        finish(&mut k, made, proved).unwrap().err(),
        Some(Error::NotSolidBecause(SolidTest::PointersInvalid))
    );

    let made = boxed(&mut k);
    assert!(finish(&mut k, made, proved).unwrap().is_ok());
}

/// A blend's input whose level-2 check its caller passed (`BlendOptions::input_checked`) is
/// taken as checked once, for that body as it came in: the expectation is the one its own
/// check gives (held to validity). The pass serves one check; a body written to since, and
/// any other body (a nested blend's), runs its own level-2 check.
#[test]
fn an_input_checked_by_the_caller_is_taken_once_and_only_as_it_came_in() {
    use crate::body::INPUT_CHECKS;
    use solidcore::primitive::api_primitives::create_box;
    use solidcore::topology::brep::SolidTest;
    let boxed = |k: &mut Kernel| create_box(k, Vec3::ZERO, 10.0, 10.0, 10.0).unwrap();
    let moved = |k: &mut Kernel| {
        let mut b = boxed(k);
        let v = b.vertex_list()[0];
        b.vertex_mut(v).unwrap().point += Vec3::new(0.1, 0.1, 0.1);
        b
    };
    let checks = || INPUT_CHECKS.with(std::cell::Cell::get);
    let mut k = Kernel::default();
    let mut input = boxed(&mut k);
    let own = blend_expect(&mut k, &mut input, Contract::Closed).unwrap();

    // taken as checked: no check, the same expectation, and a result failing the check refused
    let mut input = boxed(&mut k);
    let entry = EntryChecked::of(Some(input.write_stamps()));
    let before = checks();
    let expect = blend_expect(&mut k, &mut input, Contract::Closed).unwrap();
    assert_eq!(checks(), before, "the caller's pass stands for the check");
    assert_eq!(expect, own);
    let mut made = moved(&mut k);
    assert_eq!(
        done(&mut k, &mut made, expect, Contract::Closed).unwrap(),
        Err(Error::NotSolidBecause(SolidTest::PointersInvalid))
    );
    // once: the same body again is checked
    blend_expect(&mut k, &mut input, Contract::Closed).unwrap();
    assert_eq!(checks(), before + 1, "the pass serves one check");
    drop(entry);

    // a body written to since (a nested blend's, on a body a first pass changed) is checked
    let mut input = boxed(&mut k);
    let entry = EntryChecked::of(Some(input.write_stamps()));
    let v = input.vertex_list()[0];
    input.vertex_mut(v).unwrap().point += Vec3::new(0.1, 0.1, 0.1);
    let before = checks();
    let expect = blend_expect(&mut k, &mut input, Contract::Closed).unwrap();
    assert_eq!(checks(), before + 1, "a changed body runs its own check");
    drop(entry);
    let mut same = moved(&mut k);
    let unchecked = blend_expect(&mut k, &mut same, Contract::Closed).unwrap();
    assert_eq!(expect, unchecked);

    // another body, the same shape, is checked
    let first = boxed(&mut k);
    let _entry = EntryChecked::of(Some(first.write_stamps()));
    let mut other = boxed(&mut k);
    let before = checks();
    blend_expect(&mut k, &mut other, Contract::Closed).unwrap();
    assert_eq!(checks(), before + 1, "another body runs its own check");
}

/// An input with an edge whose tolerance is too wide for the body is held to nothing more than
/// its topology, as its check, which fails it, says.
#[test]
fn an_input_with_an_edge_too_loose_is_not_held_to_the_check() {
    use solidcore::primitive::api_primitives::create_box;
    use solidcore::topology::brep::validation::{check_brep, edge_tolerance_too_wide, CheckLevel};
    let mut k = Kernel::default();
    let mut input = create_box(&mut k, Vec3::ZERO, 10.0, 10.0, 10.0).unwrap();
    assert!(!edge_tolerance_too_wide(&input).unwrap());
    let held = blend_expect(&mut k, &mut input, Contract::Closed).unwrap();
    let e = input.edge_list()[0];
    let loose = 1000.5 * input.tolerance();
    input.edge_mut(e).unwrap().tolerance = loose;
    assert!(edge_tolerance_too_wide(&input).unwrap());
    let check = check_brep(&mut k, &mut input, CheckLevel::Level2).unwrap();
    assert!(!check.is_valid());
    let expect = blend_expect(&mut k, &mut input, Contract::Closed).unwrap();
    let bare = Expect::under(&mut k, &mut input, Proof::default(), Contract::Closed).unwrap();
    assert_eq!(expect, bare);
    assert_ne!(expect, held);
}

/// An edge the check refuses for its tolerance is found again in a body that keeps it, not in one
/// without it nor in one whose loose edge is another.
#[test]
fn a_loose_edge_kept_is_found_again() {
    let boxed = |loose: Option<usize>| {
        let b = crate::make_box([0.0; 3], [10.0, 20.0, 30.0]).unwrap();
        with_body("loose", &b, |_, b| {
            if let Some(i) = loose {
                let (e, wide) = (b.edge_list()[i], 1000.5 * b.tolerance());
                b.edge_mut(e)?.tolerance = wide;
            }
            Ok(Ok::<_, Error>(()))
        })
        .unwrap()
        .unwrap();
        b
    };
    let input = boxed(Some(0));
    assert!(boxed(Some(0)).keeps_a_loose_edge_of(&input).unwrap());
    assert!(!boxed(Some(1)).keeps_a_loose_edge_of(&input).unwrap());
    assert!(!boxed(None).keeps_a_loose_edge_of(&input).unwrap());
    assert!(!input.keeps_a_loose_edge_of(&boxed(None)).unwrap());
}

/// A blend told its input fails the caller's check starts with that answer, for that body as it
/// was told only.
#[test]
fn a_failing_input_is_told_to_its_own_blend_only() {
    let b = crate::make_box([0.0; 3], [10.0, 20.0, 30.0]).unwrap();
    let other = crate::make_box([0.0; 3], [10.0, 20.0, 30.0]).unwrap();
    let edits = b.edits_now();
    let known = |b: &Body| {
        let _blend = EntryValid::of(b);
        EntryValid::known(b, b.edits_now())
    };
    with_failing_input(&b, true, || {
        assert_eq!(known(&b), Some(false));
        assert_eq!(known(&other), None);
    });
    with_failing_input(&b, false, || assert_eq!(known(&b), None));
    assert_eq!(known(&b), None);
    assert_eq!(b.edits_now(), edits);
}

/// As the next test, for the blends that take no options ([`told`]): two distances, a chamfer of
/// two distances, a variable round.
#[test]
fn a_blend_without_options_told_its_input_passed_builds_the_same_without_checking_it() {
    use crate::body::INPUT_CHECKS;
    let checks = || INPUT_CHECKS.with(std::cell::Cell::get);
    let blends: [fn(&Body) -> Result<()>; 3] = [
        |b| fillet_two_distances(b, &[0], [1.0, 2.0], false),
        |b| chamfer_sides_facing(b, &[0], 1.0, ChamferSecond::Distance(2.0), [0.0, 0.0, 1.0]),
        |b| fillet_variable_from(b, 0, [0.0; 3], 1, &[0.0, 0.0, 1.0, 1.0], &[1.0, 2.0]),
    ];
    for (i, blend) in blends.into_iter().enumerate() {
        let made = |input_checked: Option<bool>| {
            let b = crate::make_box([0.0; 3], [10.0, 20.0, 30.0]).unwrap();
            let before = checks();
            match input_checked {
                None => blend(&b),
                Some(passed) => told(&b, passed, FinishJudge(|_| None), || blend(&b)),
            }
            .unwrap();
            (checks() - before, b.to_record().unwrap().0)
        };
        let ((own, plain), (asked, unpassed), (none, passed)) =
            (made(None), made(Some(false)), made(Some(true)));
        assert!(
            own > 0 && asked > 0,
            "blend {i}: an input not known valid is checked"
        );
        assert_eq!(none, 0, "blend {i}: the caller's pass stands for the check");
        assert_eq!(plain, unpassed, "blend {i}");
        assert_eq!(plain, passed, "blend {i}");
    }
}

/// A blend told its input passed its caller's check (`BlendOptions::input_checked`) builds
/// the same result without checking that input again; told nothing, it checks it.
#[test]
fn a_blend_of_an_input_its_caller_checked_builds_the_same_without_checking_it() {
    use crate::body::INPUT_CHECKS;
    let checks = || INPUT_CHECKS.with(std::cell::Cell::get);
    let round = |input_checked: bool| {
        let b = crate::make_box([0.0; 3], [10.0, 20.0, 30.0]).unwrap();
        let options = BlendOptions {
            input_checked,
            ..BlendOptions::default()
        };
        let before = checks();
        blend_with_turns(
            &b,
            Blend::Round,
            &[0],
            &[2.0],
            &[],
            &[],
            Corners::Filled,
            options,
        )
        .unwrap();
        (checks() - before, b.to_record().unwrap().0)
    };
    let (checked_here, made) = round(false);
    let (checked_again, taken) = round(true);
    assert_eq!(checked_here, 1, "told nothing, the blend checks its input");
    assert_eq!(
        checked_again, 0,
        "told its input passed, the blend does not check it again"
    );
    assert_eq!(taken, made, "the same result");
}

/// What the check of the blend's own body said, a pass or a failure, stands for its later tries
/// while it is as it was: not for another body, one changed since, or a blend inside the blend.
#[test]
fn a_body_s_check_is_known_to_its_own_blend_only() {
    let b = crate::make_box([0.0; 3], [10.0, 20.0, 30.0]).unwrap();
    let other = crate::make_box([0.0; 3], [10.0, 20.0, 30.0]).unwrap();
    let edits = b.edits_now();
    for passes in [true, false] {
        EntryValid::found(&b, edits, passes);
        assert_eq!(EntryValid::known(&b, edits), None, "no blend under way");
        let blend = EntryValid::of(&b);
        assert_eq!(EntryValid::known(&b, edits), None, "not found yet");
        EntryValid::found(&other, other.edits_now(), passes);
        assert_eq!(EntryValid::known(&other, other.edits_now()), None);
        EntryValid::found(&b, edits, passes);
        assert_eq!(EntryValid::known(&b, edits), Some(passes));
        assert_eq!(EntryValid::known(&b, edits + 1), None, "changed since");
        let nested = EntryValid::of(&other);
        assert_eq!(EntryValid::known(&b, edits), None);
        drop(nested);
        assert_eq!(EntryValid::known(&b, edits), Some(passes));
        drop(blend);
        assert_eq!(EntryValid::known(&b, edits), None);
    }
}

/// The caller's last try, for a blend that runs into walls square to its face, builds one run of
/// joined edges at most: edges of two runs are not said to have such walls, which would have the
/// caller build the whole refused blend again for the same refusal.
#[test]
fn edges_of_two_runs_have_no_square_walls_for_the_last_try() {
    let b = crate::make_box([0.0; 3], [10.0, 20.0, 30.0]).unwrap();
    let runs = |edges: &[usize]| {
        with_body("runs", &b, |_, b| {
            let list = b.edge_list().to_vec();
            let picked: Vec<EdgeId> = edges.iter().map(|&i| list[i]).collect();
            let runs = round_into_wall::runs_of(b, &picked)?;
            Ok(Ok::<_, Error>(runs.iter().any(|&r| r != 0)))
        })
        .unwrap()
        .unwrap()
    };
    let all: Vec<usize> = (0..12).collect();
    assert!(!runs(&all), "a box's edges are one run");
    assert!(!runs(&[0]));
    // (each edge of a box has one it shares no vertex and no face with)
    assert!((1..12).any(|i| runs(&[0, i])));
    assert!((1..12).any(|i| !runs(&[0, i])));
}

/// After a mitred try of one session, Auto's session stops once its corners are made where it
/// mitres every Turn too (two edges of a box's corner: no ball passes the sharp third), and no
/// session starts after it; where it sweeps one (a boss's foot) it goes on.
#[test]
fn an_auto_try_that_only_repeats_the_mitred_one_stops_at_its_corners() {
    use solidcore::boolean::api_brep::boolean_union;
    use solidcore::kernel::UpstreamFixes;
    use solidcore::primitive::api_primitives::create_box;
    use solidcore::Point3;
    let filletings = || FILLETINGS_RUN.with(std::cell::Cell::get);
    let mut k = Kernel::default();
    for &name in UpstreamFixes::NAMES {
        *k.fixes.flag_mut(name).unwrap() = true;
    }
    for boss in [false, true] {
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 40.0, 30.0, 10.0).unwrap();
        if boss {
            let on = create_box(&mut k, Point3::new(15.0, 10.0, 10.0), 10.0, 10.0, 5.0).unwrap();
            b = boolean_union(&mut k, b, on).unwrap();
        }
        // the boss's foot, or two top edges of the plate that meet at the origin's corner
        let wanted = |p: Vec3| {
            let near = |v: f64, at: f64| (v - at).abs() < 1e-6;
            near(p.z, 10.0)
                && if boss {
                    (14.9..25.1).contains(&p.x) && (9.9..20.1).contains(&p.y)
                } else {
                    near(p.x, 0.0) || near(p.y, 0.0)
                }
        };
        let picked: Vec<EdgeId> = b
            .edge_list()
            .iter()
            .copied()
            .filter(|&e| {
                let (Some(s), Some(t)) = edge::start_end_vertices(&b, e).unwrap() else {
                    return false;
                };
                let (s, t) = (b.vertex(s).unwrap().point, b.vertex(t).unwrap().point);
                wanted(s) && wanted(t) && wanted((s + t) * 0.5)
            })
            .collect();
        assert_eq!(picked.len(), if boss { 4 } else { 2 });
        let sizes = vec![1.0; picked.len()];
        let trim = ConcaveTrim::on();
        let p = together(
            &picked,
            Section::Round(&sizes),
            Turn::Auto,
            &[],
            &[],
            Contract::Closed,
            &trim,
        );
        let before = filletings();
        let (made, left) = in_mitre_try(MitreTry::OneSession, || {
            let made = pass_on(
                &mut k,
                &mut b,
                p.clone(),
                &mut Stopped::default(),
                &[],
                None,
            );
            if !boss {
                assert!(made.is_err(), "stopped, not refused");
                assert_eq!(mitre_try(), MitreTry::Same);
                let again = pass_on(&mut k, &mut b, p, &mut Stopped::default(), &[], None);
                assert!(again.is_err(), "nor does another session start");
            }
            made
        });
        assert_eq!(mitre_try(), MitreTry::No, "put back");
        if boss {
            assert!(matches!(made, Ok(Ok(_))), "swept and built");
            assert_eq!(left, MitreTry::No);
            assert_eq!(filletings() - before, 1);
        } else {
            assert_eq!(left, MitreTry::Same);
            assert_eq!(filletings(), before, "nothing traced");
        }
    }
}

/// A round refused because its ball is larger than the wall it rolls in is not built again with
/// Auto's turns, though it comes to corners Auto sweeps: the foot of a boss, and the floor of a
/// hole of radius 3, at 4. At 2 the two fit.
#[test]
fn a_round_refused_for_its_balls_is_not_tried_with_other_turns() {
    use crate::boolean::boolean;
    use crate::BooleanOp;
    let part = || {
        let plate = crate::make_box([0.0; 3], [60.0, 40.0, 20.0]).unwrap();
        let boss = crate::make_box([30.0, 15.0, 20.0], [10.0, 10.0, 8.0]).unwrap();
        let both = boolean(plate, boss, BooleanOp::Union).unwrap().unwrap();
        let hole = crate::make_cylinder([10.0, 20.0, 10.0], 3.0, 20.0).unwrap();
        boolean(both, hole, BooleanOp::Subtract).unwrap().unwrap()
    };
    let tried = |r: f64, turn: Turn| {
        let body = part();
        let picks = measure_body("picks", &body, |_, b| {
            let mut found = Vec::new();
            for (i, &e) in b.edge_list().iter().enumerate() {
                let (Some(s), Some(t)) = edge::start_end_vertices(b, e)? else {
                    continue;
                };
                let (s, t) = (b.vertex(s)?.point, b.vertex(t)?.point);
                let foot = |p: Vec3| {
                    (p.z - 20.0).abs() < 1e-6
                        && (29.9..40.1).contains(&p.x)
                        && (14.9..25.1).contains(&p.y)
                };
                let floor = |p: Vec3| (p.z - 10.0).abs() < 1e-6 && p.x < 14.0;
                if (foot(s) && foot(t)) || (floor(s) && floor(t)) {
                    found.push(i);
                }
            }
            Ok(found)
        })
        .unwrap();
        assert!(picks.len() >= 5, "{picks:?}");
        let options = BlendOptions {
            turn,
            ..BlendOptions::default()
        };
        let before = SESSIONS_RUN.with(std::cell::Cell::get);
        let made = blend_with(
            &body,
            Blend::Round,
            &picks,
            &[r],
            &[],
            Corners::Filled,
            options,
        );
        let sessions = SESSIONS_RUN.with(std::cell::Cell::get) - before;
        (made.map(|_| ()).map_err(|e| format!("{e:?}")), sessions)
    };
    let mitred = tried(4.0, Turn::Mitre);
    assert!(mitred.0.is_err() && mitred.1 > 0, "{mitred:?}");
    assert_eq!(tried(4.0, Turn::MitreFirst), mitred);
    assert_eq!(tried(2.0, Turn::MitreFirst).0, Ok(()));
}

/// The search where balls cross seams is made once for the same edges at the same sizes on copies
/// of the blend's body, again at another size, and outside a blend nothing is kept.
#[test]
fn the_search_for_crossed_seams_is_kept_for_one_blend() {
    use solidcore::primitive::api_primitives::create_box;
    let body = crate::make_box([0.0; 3], [20.0, 20.0, 20.0]).unwrap();
    let mut k = Kernel::default();
    let mut b = create_box(&mut k, Vec3::ZERO, 20.0, 20.0, 20.0).unwrap();
    let edges: Vec<EdgeId> = b.edge_list().iter().copied().take(2).collect();
    let kept = || KEPT_CROSSINGS.with(|c| c.borrow().as_ref().map(|(_, kept)| kept.len()));
    let mut ask = |r: f64| {
        let trim = ConcaveTrim::on();
        *trim.came_from.borrow_mut() = Some(CameFrom {
            body: std::ptr::from_ref(&body) as usize,
            edits: body.edits_now(),
            asked: edges.clone(),
            sizes: vec![r.to_bits(); 2],
        });
        let sizes = [r; 2];
        let section = Section::Round(&sizes);
        let turn = Turn::Mitre;
        let p = together(&edges, section, turn, &[], &[], Contract::Closed, &trim);
        let found = crossings_of(&k, &mut b, &p, &edges, &sizes).unwrap();
        assert!(found.is_some());
    };
    ask(1.0);
    assert_eq!(kept(), None, "no blend under way");
    let scope = CrossingsScope::of(&body);
    // (the first may write trims to the body, which is not kept)
    ask(1.0);
    ask(1.0);
    assert_eq!(kept(), Some(1));
    ask(1.0);
    assert_eq!(kept(), Some(1), "taken, not searched");
    ask(2.0);
    assert_eq!(kept(), Some(2));
    drop(scope);
    assert_eq!(kept(), None);
}

/// The routes before the session are skipped with the split armed only where they were gone through
/// with nothing noted, and never by a blend inside the blend.
#[test]
fn the_split_s_last_try_skips_only_routes_that_answered_without_it() {
    let body = crate::make_box([0.0; 3], [1.0; 3]).unwrap();
    for noted in [false, true] {
        let known = std::cell::RefCell::new(Vec::new());
        let made = or_split_at_crossings(&body, || {
            known.borrow_mut().push(early_routes_known());
            early_routes_through(noted);
            let inside = or_split_at_crossings(&body, || {
                known.borrow_mut().push(early_routes_known());
                early_routes_through(!noted);
                Err(Error::NoRoom)
            });
            assert!(inside.is_err());
            if seam_split() == SeamSplit::Watching(false) {
                SEAM_SPLIT.with(|c| c.set(SeamSplit::Watching(true)));
            }
            Err(Error::NoRoom)
        });
        assert!(made.is_err());
        assert_eq!(known.take(), [false, false, !noted, false]);
    }
}

/// A 0.5 mm riser below a tread from x = 11.03 to 12: the ordinary workflow refuses unit rounds.
/// The coupled pair's tread contact, 13-sqrt(7)/2 = 11.677, lies on that tread.
#[test]
fn a_paired_riser_is_built_only_where_it_is_asked_for() {
    use solidcore::eval::Frame;
    use solidcore::math::Point2;
    use solidcore::prism::extrude::extrude_region;
    use solidcore::prism::profile::{Loop2, Region2, Seg2};
    let mut k = Kernel::default();
    let vertices: Vec<_> = [
        (11.03, 0.0),
        (20.0, 0.0),
        (20.0, 3.0),
        (12.0, 3.0),
        (12.0, 3.5),
        (11.03, 3.5),
    ]
    .into_iter()
    .map(|(x, y)| Point2::new(x, y))
    .collect();
    let region = Region2 {
        outer: Loop2 {
            segs: vertices
                .iter()
                .zip(vertices.iter().cycle().skip(1))
                .map(|(&a, &b)| Seg2::Line { a, b })
                .collect(),
        },
        holes: Vec::new(),
    };
    let frame = Frame {
        origin: [0.0; 3],
        x_axis: [1.0, 0.0, 0.0],
        y_axis: [0.0, 1.0, 0.0],
    };
    let brep = extrude_region(&mut k, &frame, &region, 0.0, 10.0).unwrap();
    let picks: Vec<_> = brep
        .edge_list()
        .iter()
        .enumerate()
        .filter_map(|(i, &edge)| {
            let (Some(a), Some(b)) = edge::start_end_vertices(&brep, edge).unwrap() else {
                return None;
            };
            let a = brep.vertex(a).unwrap().point;
            let b = brep.vertex(b).unwrap().point;
            ((a.x - 12.0).abs() < 1e-10
                && (a.z - b.z).abs() > 9.0
                && ((a.y - 3.0).abs() < 1e-10 || (a.y - 3.5).abs() < 1e-10))
                .then_some(i)
        })
        .collect();
    assert_eq!(picks.len(), 2);
    let body = Body::new(brep);
    let options = BlendOptions::default();
    let invalid = blend_with(
        &body,
        Blend::Round,
        &picks,
        &[1.0],
        &[],
        Corners::Filled,
        BlendOptions {
            chamfer_corner: ChamferCorner::Facet,
            ..options
        },
    );
    assert!(matches!(invalid, Err(Error::Argument)), "{invalid:?}");
    // The ordinary blend refuses by itself: the pair is never its answer.
    let ordinary = blend_with(
        &body,
        Blend::Round,
        &picks,
        &[1.0],
        &[],
        Corners::Filled,
        options,
    );
    assert!(
        ordinary.is_err(),
        "ordinary workflow unexpectedly built: {ordinary:?}"
    );
    let coupled = blend_with(
        &body,
        Blend::Round,
        &picks,
        &[1.0],
        &[],
        Corners::Filled,
        BlendOptions {
            paired_riser: true,
            ..options
        },
    );
    assert!(coupled.is_ok(), "{coupled:?}");
}

/// The ledge's concave foot and a convex edge meet at its end. Even when the
/// blend is refused, separating them would discard their corner construction.
#[test]
fn sides_in_turns_leave_shared_vertex_refusals_unchanged() {
    let slab = crate::make_box([0.0, -10.0, -10.0], [10.0, 20.0, 10.0]).unwrap();
    let riser = crate::make_box([0.0; 3], [10.0; 3]).unwrap();
    let body = crate::boolean::boolean(slab, riser, crate::BooleanOp::Union)
        .unwrap()
        .unwrap();
    let picks = measure_body("shared_vertex_picks", &body, |k, b| {
        let edges = b.edge_list().to_vec();
        for (i, &a) in edges.iter().enumerate() {
            let ca = is_concave_edge(k, b, a)?;
            let (a0, a1) = edge::start_end_vertices(b, a)?;
            for (j, &z) in edges.iter().enumerate().skip(i + 1) {
                let (z0, z1) = edge::start_end_vertices(b, z)?;
                if ca != is_concave_edge(k, b, z)?
                    && [a0, a1]
                        .iter()
                        .flatten()
                        .any(|v| [z0, z1].contains(&Some(*v)))
                {
                    return Ok(Ok::<_, Error>(Some([i, j])));
                }
            }
        }
        Ok(Ok(None))
    })
    .unwrap()
    .unwrap()
    .unwrap();
    let before = blend(&body, Blend::Round, &picks, &[100.0], &[], Corners::Filled).unwrap_err();
    for edges in [picks, [picks[1], picks[0]]] {
        let asked = Asked {
            order: None,
            edges: &edges,
            each: &[100.0; 2],
            edge_turns: &[],
            split: SplitEnds::No,
        };
        for sides in [[Side::Concave, Side::Convex], [Side::Convex, Side::Concave]] {
            for alone in [false, true] {
                let made = sides_in_turns(&body, asked, BlendOptions::default(), sides, alone);
                assert!(made.unwrap().is_none());
            }
        }
    }
    let after = blend(&body, Blend::Round, &picks, &[100.0], &[], Corners::Filled).unwrap_err();
    assert_eq!(before, after);
}

/// A caller's last try for walls square to a face is counted only where it has walls to build with: on
/// a step the concave foot has none, whatever the size, and edges of two sizes are never built so.
/// Asking leaves the body as it was, for the retries after a refusal.
#[test]
fn a_part_without_square_walls_asks_for_no_last_try() {
    let slab = crate::make_box([0.0, -10.0, -10.0], [10.0, 20.0, 10.0]).unwrap();
    let riser = crate::make_box([0.0; 3], [10.0; 3]).unwrap();
    let body = crate::boolean::boolean(slab, riser, crate::BooleanOp::Union)
        .unwrap()
        .unwrap();
    let concave = measure_body("concave_edges", &body, |k, b| {
        let mut concave = Vec::new();
        for (i, e) in b.edge_list().to_vec().into_iter().enumerate() {
            if is_concave_edge(k, b, e)? {
                concave.push(i);
            }
        }
        Ok(concave)
    })
    .unwrap();
    assert!(!concave.is_empty());
    let edits = body.edits_now();
    for square_only in [false, true] {
        for &i in &concave {
            assert!(!square_walls_planned(
                &body,
                None,
                &[i],
                &[100.0],
                square_only
            ));
        }
        assert!(!square_walls_planned(
            &body,
            None,
            &[0, 1],
            &[1.0, 2.0],
            square_only
        ));
    }
    assert_eq!(body.edits_now(), edits);
}

/// #40031: `sides_in_turns` with `[Side::Concave, Side::Convex]` must refuse whenever the second
/// (convex) turn rolls onto or touches a non-planar round face made by the first (concave) turn,
/// preventing a low step from silently shifting outward when convex-first is unavailable. When the
/// two rounds stay apart on a tall step, both orders succeed with the same volume.
#[test]
fn concave_first_sides_in_turns_refuses_when_convex_turn_touches_concave_round() {
    let find_edge = |body: &Body, q: Vec3| -> usize {
        measure_body("find_step_edge", body, |k, b| {
            for (i, e) in b.edge_list().to_vec().into_iter().enumerate() {
                if runs_through(k, b, e, (q, 1e-6))? {
                    return Ok(Ok::<_, Error>(Some(i)));
                }
            }
            Ok(Ok(None))
        })
        .unwrap()
        .unwrap()
        .unwrap()
    };

    // Low step (h = 5.402, r = 4.767 -> 2 r > h): concave-first must return None (body untouched),
    // while convex-first succeeds with the true convex-first S-curve volume.
    let base = crate::make_box([0.0, 0.0, 0.0], [30.0, 20.0, 10.0]).unwrap();
    let step = crate::make_box([0.0, 6.141, 10.0], [30.0, 13.859, 5.402]).unwrap();
    let low = crate::boolean::boolean(base, step, crate::BooleanOp::Union)
        .unwrap()
        .unwrap();
    let hole = crate::make_cylinder([17.0, 10.59, -20.0], 0.321, 60.0).unwrap();
    let low = crate::boolean::boolean(low, hole, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let low_picks = [
        find_edge(&low, Vec3::new(5.0, 6.141, 10.0)),
        find_edge(&low, Vec3::new(5.0, 6.141, 15.402)),
    ];
    let low_asked = Asked {
        order: None,
        edges: &low_picks,
        each: &[4.767; 2],
        edge_turns: &[],
        split: SplitEnds::No,
    };
    let opts = BlendOptions {
        edge_overflow: EdgeOverflow::RollPast,
        ..BlendOptions::default()
    };

    let low_cc = low.copy().unwrap();
    let v_before = low_cc.volume(1e-9).unwrap();
    assert!(sides_in_turns(
        &low_cc,
        low_asked,
        opts,
        [Side::Concave, Side::Convex],
        true
    )
    .unwrap()
    .is_none());
    assert!((low_cc.volume(1e-9).unwrap() - v_before).abs() < 1e-9);

    let low_cx = low.copy().unwrap();
    assert!(sides_in_turns(
        &low_cx,
        low_asked,
        opts,
        [Side::Convex, Side::Concave],
        true
    )
    .unwrap()
    .is_some());
    assert!((low_cx.volume(1e-9).unwrap() - 8164.683751).abs() < 1e-3);

    // Tall step (h = 12.0, r = 3.0 -> 2 r < h): the two rounds do not touch, so both orders build
    // the exact same volume.
    let base = crate::make_box([0.0, 0.0, 0.0], [30.0, 20.0, 10.0]).unwrap();
    let step = crate::make_box([0.0, 8.0, 10.0], [30.0, 12.0, 12.0]).unwrap();
    let tall = crate::boolean::boolean(base, step, crate::BooleanOp::Union)
        .unwrap()
        .unwrap();
    let tall_picks = [
        find_edge(&tall, Vec3::new(5.0, 8.0, 10.0)),
        find_edge(&tall, Vec3::new(5.0, 8.0, 22.0)),
    ];
    let tall_asked = Asked {
        order: None,
        edges: &tall_picks,
        each: &[3.0; 2],
        edge_turns: &[],
        split: SplitEnds::No,
    };
    let tall_cc = tall.copy().unwrap();
    let tall_cx = tall.copy().unwrap();
    assert!(sides_in_turns(
        &tall_cc,
        tall_asked,
        opts,
        [Side::Concave, Side::Convex],
        true
    )
    .unwrap()
    .is_some());
    assert!(sides_in_turns(
        &tall_cx,
        tall_asked,
        opts,
        [Side::Convex, Side::Concave],
        true
    )
    .unwrap()
    .is_some());
    assert!((tall_cc.volume(1e-9).unwrap() - tall_cx.volume(1e-9).unwrap()).abs() < 1e-6);
}

/// The rim of a cylinder cut in three, one cut at the wall's own seam: the other two vertices have
/// only picks, so the splits are looked for though that seam is all else that meets the rim, and
/// two of the pieces are joined (the kernel's removal keeps the last vertex). The rim uncut has
/// nothing to take out.
#[test]
fn a_rim_in_pieces_is_joined_though_only_the_wall_s_own_seam_meets_it() {
    let whole = crate::make_cylinder([0.0; 3], 12.0, 6.0).unwrap();
    let pieces_and_left = |body: &Body| {
        measure_body("rim_pieces", body, |k, b| {
            let mut picks: Vec<EdgeId> = Vec::new();
            for q in [[7.2, 9.6], [-12.0, 0.0], [7.2, -9.6]] {
                for e in b.edge_list().to_vec() {
                    if !picks.contains(&e)
                        && runs_through(k, b, e, (Vec3::new(q[0], q[1], 6.0), 1e-6))?
                    {
                        picks.push(e);
                    }
                }
            }
            let sizes = vec![1.0; picks.len()];
            let left = without_splits_at_picks(k, b, &picks, &sizes)?;
            Ok(vec![picks.len(), left.map_or(0, |(_, left, _)| left.len())])
        })
        .unwrap()
    };
    assert_eq!(pieces_and_left(&whole), [1, 0]);
    let order = whole.own_order();
    let cuts = [[-7.2, 9.6, 6.0], [-7.2, -9.6, 6.0]];
    let rim = measure_body("rim", &whole, |k, b| {
        let q = Vec3::new(-12.0, 0.0, 6.0);
        let mut found = Vec::new();
        for (i, e) in b.edge_list().to_vec().into_iter().enumerate() {
            if runs_through(k, b, e, (q, 1e-6))? {
                found.push(i);
            }
        }
        Ok(found)
    })
    .unwrap()[0];
    let (cut, _) = crate::trim::split_edges_at(&whole, &order, &cuts.map(|p| (rim, p)))
        .unwrap()
        .unwrap();
    assert_eq!(pieces_and_left(&cut), [3, 2]);
}

/// A 1 high boss with only its top rounded, at the wall's height too: the foot is still a
/// crease, the top edge is gone.
#[test]
fn an_edge_left_on_a_crease_is_seen_and_a_rounded_one_is_not() {
    let plate = crate::make_box([-30.0, -30.0, 0.0], [60.0, 60.0, 5.0]).unwrap();
    let boss = crate::make_cylinder([0.0; 3], 12.0, 6.0).unwrap();
    let part = crate::boolean::boolean(plate, boss, crate::BooleanOp::Union)
        .unwrap()
        .unwrap();
    let [top, foot] = [6.0, 5.0].map(|z| {
        measure_body("boss_rim", &part, |k, b| {
            let q = Vec3::new(0.0, -12.0, z);
            for (i, e) in b.edge_list().to_vec().into_iter().enumerate() {
                if runs_through(k, b, e, (q, 1e-6))? {
                    return Ok(Ok::<_, Error>(Some(i)));
                }
            }
            Ok(Ok(None))
        })
        .unwrap()
        .unwrap()
        .unwrap()
    });
    for r in [0.5, 1.0] {
        let out = part.copy().unwrap();
        blend(&out, Blend::Round, &[top], &[r], &[], Corners::Filled).unwrap();
        assert!(left_sharp(&part, &[foot], &out).unwrap(), "{r}");
        assert!(left_sharp(&part, &[top, foot], &out).unwrap(), "{r}");
        assert!(!left_sharp(&part, &[top], &out).unwrap(), "{r}");
    }
}
