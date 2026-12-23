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

/// A 10 x 10 x 10 box.
fn a_box() -> Body {
    let mut k = Kernel::default();
    let b = solidcore::primitive::api_primitives::create_box(&mut k, Vec3::ZERO, 10.0, 10.0, 10.0)
        .unwrap();
    Body::new(b)
}

/// `again` with a blend of a box whose first try is refused with `refusal` and whose second
/// builds, or finds nothing to change and is refused alike: built, or refused, where nothing else
/// happens between the two; where another call changes the box between them,
/// [`Error::ChangedMeanwhile`], the box as that call left it.
fn keeps_nothing_on_a_changed_body(
    refusal: &Error,
    again: impl Fn(&Body, &dyn Fn() -> Result<()>) -> Result<()>,
) {
    for (changed, finds) in [(false, true), (true, true), (false, false), (true, false)] {
        let body = a_box();
        let before = body.edits_now();
        let tries = std::cell::Cell::new(0);
        let blend = || {
            tries.set(tries.get() + 1);
            let first = tries.get() == 1;
            // a picked edge gone: nothing is opened to change
            if !first && !finds {
                return Err(refusal.clone());
            }
            let made = with_body("a try", &body, |_, _| {
                Ok(if first { Err(refusal.clone()) } else { Ok(()) })
            });
            if first && changed {
                std::thread::scope(|s| {
                    s.spawn(|| {
                        let r: Result<()> = with_body("the other edit", &body, |_, _| Ok(()));
                        assert!(r.is_ok());
                    })
                    .join()
                    .unwrap();
                });
            }
            made?
        };
        let made = again(&body, &blend);
        assert_eq!(tries.get(), 2, "{refusal:?}");
        // at most one kept edit: the second try's, or the other call's
        let kept = u64::from(changed || finds);
        assert_eq!(body.edits_now(), before.wrapping_add(kept), "{refusal:?}");
        let expected = if changed {
            Err(Error::ChangedMeanwhile)
        } else if finds {
            Ok(())
        } else {
            Err(refusal.clone())
        };
        assert_eq!(made, expected, "{refusal:?}");
        assert_eq!(body.lock().face_list().len(), 6);
    }
}

#[test]
fn a_try_at_a_looser_tolerance_keeps_nothing_on_a_body_changed_since_the_first() {
    keeps_nothing_on_a_changed_body(&Error::NotSolid, |body, blend| {
        or_at_a_looser_tolerance(body, blend)
    });
}

#[test]
fn a_try_split_at_crossings_keeps_nothing_on_a_body_changed_since_the_first() {
    keeps_nothing_on_a_changed_body(&Error::NoRoom, |body, blend| {
        or_split_at_crossings(body, || {
            // as a session notes a round whose contact may cross a seam
            if seam_split() == SeamSplit::Watching(false) {
                SEAM_SPLIT.with(|c| c.set(SeamSplit::Watching(true)));
            }
            blend()
        })
    });
}

#[test]
fn a_try_with_joined_seams_keeps_nothing_on_a_body_changed_since_the_first() {
    keeps_nothing_on_a_changed_body(&Error::NoRoom, |body, blend| {
        // as a session says it saw a seam inside the blend's band and left it there
        or_join_band_seams(body, |_| (blend(), true))
    });
}

#[test]
fn a_try_without_the_concave_trim_keeps_nothing_on_a_body_changed_since_the_first() {
    keeps_nothing_on_a_changed_body(&Error::NoRoom, |body, blend| {
        ConcaveTrim::run_or_retry(body, |trim| {
            // as a session notes that it took the trim
            trim.taken.set(true);
            blend()
        })
    });
}

/// The places of a blend's edges are read off the body itself; that is no change of it, or a
/// later try would find a body changed that no other call touched.
#[test]
fn reading_the_places_of_the_edges_is_no_change_of_the_body() {
    let body = a_box();
    let before = body.edits_now();
    assert_eq!(native_places(&body, None, &[2, 0]), Ok(Some(vec![2, 0])));
    assert_eq!(body.edits_now(), before);
}
