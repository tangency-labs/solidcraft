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

/// A ball of radius 10 with a bore of radius 6 through its centre leaning 45 degrees, and the
/// bore's rim on the upper side (#41978). A pole of the ball lies 1.418 from it, so a round of 1
/// is refused until the ball is placed with its poles off the rim.
#[allow(clippy::disallowed_methods)] // finds the edges the test picks, not ops computing geometry
fn ball_with_a_leaning_bore() -> (Body, Vec<usize>) {
    let tool = crate::make_cylinder([0.0, 0.0, -20.0], 6.0, 40.0).unwrap();
    let lean = crate::affine::rotation([0.0; 3], [0.0, 1.0, 0.0], std::f64::consts::FRAC_PI_4);
    tool.transform(&lean.unwrap()).unwrap();
    let ball = crate::make_sphere([0.0; 3], 10.0).unwrap();
    let part = crate::boolean::boolean(ball, tool, crate::BooleanOp::Subtract);
    let part = part.unwrap().unwrap();
    let rim = measure_body("rim", &part, |k, b| {
        let mut rim = Vec::new();
        for (i, e) in b.edge_list().to_vec().into_iter().enumerate() {
            let along = edge::interval(b, e)?;
            let Some(curve) = edge::curve(b, e)? else {
                continue;
            };
            let at = curve.evaluate_point(k, along.evaluate(0.5))?;
            let height = (at.x + at.z) * std::f64::consts::FRAC_1_SQRT_2;
            if edge::faces(b, e, None)?.len() == 2 && (height - 8.0).abs() < 1e-6 {
                rim.push(i);
            }
        }
        Ok(rim)
    })
    .unwrap();
    assert!(!rim.is_empty());
    (part, rim)
}

/// One run of a round of 1 on `rim`, with none of the tries around it.
fn round_once(body: &Body, rim: &[usize]) -> Result<Blended> {
    blend_routes(
        body,
        None,
        Blend::Round,
        rim,
        &[1.0],
        &[],
        &[],
        Corners::Filled,
        BlendOptions::default(),
        InTurn::No,
        SplitEnds::No,
    )
}

/// Of two refusals beside a ball's pole the one returned comes with its own words: the first's,
/// or the second's where its largest fit is larger and builds.
#[test]
fn a_refusal_beside_a_ball_s_pole_keeps_its_own_words() {
    let (body, rim) = ball_with_a_leaning_bore();
    let too_large = |size: f64| Error::TooLarge {
        size,
        kind: FitKind::Radius,
        at: None,
        face: None,
        why: None,
        builds: false,
        below: None,
    };
    for (size, builds, words) in [
        (0.2, true, "first"),
        (0.9, true, "second"),
        (0.9, false, "first"),
    ] {
        let second = too_large(size);
        let runs = std::cell::Cell::new(0);
        let asked = SecondRun::Edges(&body, &rim, picked_ends(&body, &rim));
        let made = or_with_poles_off(
            &asked,
            |at| Ok(builds && at == size),
            || {
                runs.set(runs.get() + 1);
                if runs.get() == 1 {
                    assert!(round_once(&body, &rim).is_err());
                    crate::session::failure_back((None, Some("first".into())));
                    Err::<(), _>(too_large(0.5))
                } else {
                    crate::session::failure_back((None, Some("second".into())));
                    Err(second.clone())
                }
            },
        );
        assert_eq!(runs.get(), 2, "a pole beside the rim");
        let first = words == "first";
        assert_eq!(made, Err(if first { too_large(0.5) } else { second }));
        assert_eq!(crate::session::failed_so_far().1.as_deref(), Some(words));
    }
}

/// Another call that changes the body between the two runs beside a ball's pole: the picks may
/// name other edges now, so the second run doesn't start.
#[test]
fn a_body_changed_before_the_second_run_beside_a_pole_is_left_alone() {
    let (body, rim) = ball_with_a_leaning_bore();
    let runs = std::cell::Cell::new(0);
    let asked = SecondRun::Edges(&body, &rim, picked_ends(&body, &rim));
    let made = or_with_poles_off(
        &asked,
        |_| Ok(false),
        || {
            runs.set(runs.get() + 1);
            let made = round_once(&body, &rim);
            body.transform(&crate::affine::translation([1.0, 0.0, 0.0]).unwrap())
                .unwrap();
            made
        },
    );
    assert_eq!(made.err(), Some(Error::ChangedMeanwhile));
    assert_eq!(runs.get(), 1);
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

/// #36093 review: whether a refusal is a failure that was only given a size is its own reason's to
/// say. It was a mark the session left beside the refusal, which stayed when a later try refused
/// for want of room: that refusal then went on to a build meant for blends that failed. And a
/// round's end that could not be met with a sphere is still what a turn of the sphere's seam
/// answers once it names a size, which hid it from that turn.
#[test]
fn a_failure_given_a_size_is_known_by_the_refusal_s_own_reason() {
    use RoomReason as R;
    let refused = |why| Error::TooLarge {
        size: 4.0,
        kind: FitKind::Radius,
        at: None,
        face: None,
        why,
        builds: false,
        below: None,
    };
    let failures = [
        R::PastFacesNotBuilt,
        R::PastFacesCornerNotBuilt,
        R::PastFacesEndNotBuilt,
    ];
    for why in failures {
        assert!(refused(Some(why)).is_a_failure_given_a_size(), "{why:?}");
        assert!(why.sized_on_its_faces(), "{why:?}");
        assert_eq!(
            refused(Some(why)).remedy(),
            Some(crate::error::Remedy::Resize { fit: None }),
            "no bound: {why:?}"
        );
        assert_eq!(
            side_face_across_seam(&refused(Some(why))),
            why == R::PastFacesEndNotBuilt,
            "{why:?}"
        );
    }
    for why in [
        None,
        Some(R::RailLeavesFace),
        Some(R::RailLeavesFaceAtEnd),
        Some(R::FaceConsumed),
        Some(R::CornerNotBuilt),
        Some(R::PastFaces),
    ] {
        assert!(!refused(why).is_a_failure_given_a_size(), "{why:?}");
        // a want of room given a size is one still, for whoever builds such a blend another way
        assert_eq!(
            refused(why).is_no_room_given_a_size(),
            matches!(why, Some(R::PastFaces | R::RailLeavesFaceAtEnd)),
            "{why:?}"
        );
        assert_eq!(
            why.is_some_and(R::sized_on_its_faces),
            why == Some(R::PastFaces)
        );
        assert!(!side_face_across_seam(&refused(why)), "{why:?}");
    }
}

/// #13832: each cause the kernel gives for a corner no setback builds is the operation's own of
/// that name, with the corner's vertex by its place; another refusal is none.
#[test]
fn a_corner_no_setback_builds_keeps_the_kernels_cause() {
    use solidcore::blend::blend_refusal::SetbackUncertifiedWhy as Kernels;
    use solidcore::error::SM_ERR;
    use solidcore::primitive::api_primitives::create_box;
    let mut k = Kernel::default();
    let b = create_box(&mut k, solidcore::Point3::new(0.0, 0.0, 0.0), 1.0, 1.0, 1.0).unwrap();
    let vertex = b.vertex_list()[3];
    let of =
        |refusal: BlendRefusal| uncertified_corner(Names::of(&b), &refusal.error("op", SM_ERR));
    for (why, want) in [
        (Kernels::ConcaveFill, UncertifiedWhy::ConcaveFill),
        (Kernels::ConvexFill, UncertifiedWhy::ConvexFill),
        (Kernels::PastRoom, UncertifiedWhy::PastRoom),
        (Kernels::PieceHoldsEdge, UncertifiedWhy::PieceHoldsEdge),
        (Kernels::SpringLeaves, UncertifiedWhy::SpringLeaves),
    ] {
        let refusal = BlendRefusal::SetbackUncertified { vertex, why };
        assert_eq!(of(refusal), Some((Some(3), want)));
    }
    assert_eq!(
        of(BlendRefusal::SetbackUncertifiedWithinRails { vertex, reach: 2.5 }),
        Some((Some(3), UncertifiedWhy::RailsReach { reach: 2.5 }))
    );
    let least = BlendRefusal::SetbackTooShort {
        vertex,
        least: 2.5,
        why: SetbackTooShortWhy::RailsCross,
    };
    assert_eq!(of(least), None);
}

/// #13832: of two sides refused without room, the answer is the first that names its corner or
/// gives its reason, whichever side it is; where neither does, the first.
#[test]
fn of_two_refusals_without_room_the_one_naming_its_corner_is_kept() {
    let named = |vertex| Error::SetbackUncertified {
        vertex: Some(vertex),
        at: None,
        why: UncertifiedWhy::ConvexFill,
    };
    let of = |first: Error, second: Error| {
        clearer_no_room(Some(clearer_no_room(None, (first, 1))), (second, 2))
    };
    assert_eq!(of(Error::NoRoom, named(7)), (named(7), 2));
    assert_eq!(of(named(7), Error::NoRoom), (named(7), 1));
    assert_eq!(of(named(7), named(8)), (named(7), 1));
    assert_eq!(of(Error::NoRoom, Error::NoRoom), (Error::NoRoom, 1));
    let because = || Error::NoRoomBecause {
        kind: FitKind::Radius,
        why: RoomReason::RailLeavesFace,
        said: None,
        at: None,
        face: None,
    };
    assert_eq!(of(Error::NoRoom, because()), (because(), 2));
    assert_eq!(of(because(), named(7)), (because(), 1));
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
        done(&mut k, &mut made, expect, Contract::Closed)
            .unwrap()
            .map_err(|e| e.not_solid_test()),
        Err(Some(SolidTest::PointersInvalid))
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

/// tangency-labs/solidcraft#40400: a closed result the validity check refuses says where: here
/// one face of a box has a domain its edges' trims lie outside of, and the point given is the
/// middle of one of the box's edges, each of which runs from a corner to the next (0 or 10 in two
/// coordinates, 5 in the third). The words name the point and do not call the box open.
#[test]
fn a_closed_result_the_check_refuses_says_where() {
    use solidcore::geom::extent2d::Extent2d;
    use solidcore::primitive::api_primitives::create_box;
    use solidcore::topology::brep::p2::{create_missing_uv_trim_curves, is_manifold_solid};
    let boxed = |k: &mut Kernel| create_box(k, Vec3::ZERO, 10.0, 10.0, 10.0).unwrap();
    let mut k = Kernel::default();
    let mut input = boxed(&mut k);
    let expect = blend_expect(&mut k, &mut input, Contract::Closed).unwrap();
    let mut made = boxed(&mut k);
    create_missing_uv_trim_curves(&k, &mut made).unwrap();
    let f = made.face_list()[0];
    made.face_mut(f).unwrap().uv_domain = Extent2d::from_bounds(100.0, 100.0, 110.0, 110.0);
    assert!(is_manifold_solid(&made).unwrap(), "the box is closed");
    let e = done(&mut k, &mut made, expect, Contract::Closed)
        .unwrap()
        .unwrap_err();
    assert!(e.not_solid_test().is_some(), "{e:?}");
    let at = e.not_solid_at().unwrap();
    let near = |x: f64, want: f64| (x - want).abs() < 1e-9;
    assert_eq!(at.iter().filter(|&&x| near(x, 5.0)).count(), 1, "{at:?}");
    assert_eq!(
        at.iter()
            .filter(|&&x| near(x, 0.0) || near(x, 10.0))
            .count(),
        2,
        "{at:?}"
    );
    let words = e.to_string();
    let [x, y, z] = at;
    assert!(
        words.contains(&format!("through ({x:.3}, {y:.3}, {z:.3})")),
        "{words}"
    );
    assert!(!words.contains("not a closed solid"), "{words}");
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
        finish(&mut k, made, proved)
            .unwrap()
            .err()
            .and_then(|e| e.not_solid_test()),
        Some(SolidTest::PointersInvalid)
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
        done(&mut k, &mut made, expect, Contract::Closed)
            .unwrap()
            .map_err(|e| e.not_solid_test()),
        Err(Some(SolidTest::PointersInvalid))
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

/// A variable round is tried as before first, and in the other ways only where that is refused
/// (#29650): the first that builds is the round, and where none does the first refusal is the
/// answer. A stop, and a refusal that no run-on changes, is passed on at once.
#[test]
fn a_round_s_other_run_ons_are_tried_only_after_it_is_refused() {
    use RunOn::{Held, NearerEnd, ShortOfOtherEnd};
    let tried_of = |says: [Result<()>; 3]| {
        let tried = std::cell::RefCell::new(Vec::new());
        let done =
            first_run_on_that_builds(held_then(|| &[ShortOfOtherEnd, NearerEnd]), |run_on| {
                tried.borrow_mut().push(run_on);
                let [held, short, nearer] = &says;
                match run_on {
                    Held => held.clone(),
                    ShortOfOtherEnd => short.clone(),
                    _ => nearer.clone(),
                }
            });
        (done, tried.into_inner())
    };
    // (the other ways are not even asked for where the first builds)
    let built = first_run_on_that_builds(held_then(|| unreachable!()), |_| Ok(()));
    assert_eq!(built, Ok(()));
    let no = |why| Err(Error::Unsupported(why));
    let stop = || Err(Error::Cancelled);
    for (says, want, tried) in [
        ([Ok(()), no("b"), no("c")], Ok(()), &[Held][..]),
        ([no("a"), Ok(()), no("c")], Ok(()), &[Held, ShortOfOtherEnd]),
        (
            [no("a"), no("b"), no("c")],
            no("a"),
            &[Held, ShortOfOtherEnd, NearerEnd],
        ),
        ([stop(), Ok(()), Ok(())], stop(), &[Held]),
        ([no("a"), stop(), Ok(())], stop(), &[Held, ShortOfOtherEnd]),
        (
            [Err(Error::Argument), Ok(()), Ok(())],
            Err(Error::Argument),
            &[Held],
        ),
    ] {
        assert_eq!(tried_of(says), (want, tried.to_vec()));
    }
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
                let made = sides_in_turns(
                    &body,
                    asked,
                    BlendOptions::default(),
                    sides,
                    alone,
                    OntoEarlier::Allowed,
                );
                assert!(made.unwrap().is_none());
            }
        }
    }
    let after = blend(&body, Blend::Round, &picks, &[100.0], &[], Corners::Filled).unwrap_err();
    assert_eq!(before, after);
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
        true,
        OntoEarlier::Allowed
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
        true,
        OntoEarlier::Allowed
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
        true,
        OntoEarlier::Allowed
    )
    .unwrap()
    .is_some());
    assert!(sides_in_turns(
        &tall_cx,
        tall_asked,
        opts,
        [Side::Convex, Side::Concave],
        true,
        OntoEarlier::Allowed
    )
    .unwrap()
    .is_some());
    assert!((tall_cc.volume(1e-9).unwrap() - tall_cx.volume(1e-9).unwrap()).abs() < 1e-6);
}

/// An elliptic cylinder (10 x 6 x 8) with its top rim chamfered by 2: the chamfer's faces are
/// proved where they are made, so reading the body's record back proves none of them again. The
/// record weighs every point 1, and the nets are made without weights
/// (tangency-labs/solidcraft#36674).
#[test]
fn an_elliptic_rims_chamfer_is_read_back_without_a_second_proof() {
    use crate::sweep::{extrude, Curve, DraftCorner};
    use solidcore::kernel::{UpstreamFixes, WorkCounters};
    use solidcore_record::brep::Surface;
    crate::session::set_thread_fixes(UpstreamFixes::NAMES.iter().copied()).unwrap();
    let (a, c, w) = (10.0, 6.0, std::f64::consts::FRAC_1_SQRT_2);
    let axes = [[a, 0.0], [0.0, c], [-a, 0.0], [0.0, -c]];
    let profile: Vec<Curve> = (0..4)
        .map(|i| {
            let (p, q) = (axes[i], axes[(i + 1) % 4]);
            Curve::Nurbs {
                degree: 2,
                points: vec![
                    [p[0], p[1], 0.0, 1.0],
                    [p[0] + q[0], p[1] + q[1], 0.0, w],
                    [q[0], q[1], 0.0, 1.0],
                ],
                knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            }
        })
        .collect();
    let up = [0.0, 0.0, 1.0];
    let body = extrude(&profile, up, 8.0, 0.0, DraftCorner::default(), true).unwrap();
    let rim = [[1.0, 1.0], [-1.0, 1.0], [-1.0, -1.0], [1.0, -1.0]].map(|s| {
        let q = Vec3::new(s[0] * a * w, s[1] * c * w, 8.0);
        measure_body("rim", &body, |k, b| {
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
    crate::session::certifying(true, || {
        blend(&body, Blend::Chamfer, &rim, &[2.0], &[], Corners::Filled).unwrap();
        let (mut record, _) = body.to_record().unwrap();
        let mut blends = 0;
        for f in &mut record.faces {
            if !matches!(f.surface, Surface::Blend { .. }) {
                continue;
            }
            blends += 1;
            if let Some(Surface::Spline {
                u_knots,
                v_knots,
                points,
            }) = f.nurbs.as_deref().cloned()
            {
                let weigh = |p: &[f64; 3]| [p[0], p[1], p[2], 1.0];
                f.nurbs = Some(
                    Surface::RationalSpline {
                        u_knots,
                        v_knots,
                        homogeneous: points
                            .iter()
                            .map(|row| row.iter().map(weigh).collect())
                            .collect(),
                    }
                    .into(),
                );
            }
        }
        assert_eq!(blends, 4, "the chamfer kept its definitions");
        let (_, proofs) = crate::session::counted(WorkCounters::blends_recertified, || {
            Body::from_record(&record, true).unwrap()
        });
        assert_eq!(proofs, 0);
    });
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
        assert!(left_sharp(&part, &[foot], &out).unwrap().is_some(), "{r}");
        assert!(
            left_sharp(&part, &[top, foot], &out).unwrap().is_some(),
            "{r}"
        );
        assert!(left_sharp(&part, &[top], &out).unwrap().is_none(), "{r}");
    }
}

/// #41948: a chamfer that runs onto a round notes its width, and where that attempt is refused
/// afterwards, the retry that builds in full must not be reported with the refused one's width.
/// The part is an L 10 long whose 3 mm strip ends in a round of 2, so 1 mm of flat is left and a
/// chamfer of 1.5 runs onto the round. The first attempt chamfers a copy so, and also half the rim
/// of a leaning hole, whose wedge runs from 60 to 120 degrees and so asks for the retry, and is
/// refused; the second builds without a chamfer. An attempt that builds keeps its width.
#[test]
fn a_refused_attempt_leaves_no_narrow_width_for_the_retry_that_builds() {
    crate::session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied())
        .unwrap();
    let find_edge = |body: &Body, q: Vec3| -> usize {
        measure_body("find_strip_edge", body, |k, b| {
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
    let strip = crate::make_box([-10.0, -5.0, 0.0], [13.0, 5.0, 10.0]).unwrap();
    let wall = crate::make_box([-10.0, 0.0, 0.0], [10.0, 10.0, 10.0]).unwrap();
    let part = crate::boolean::boolean(strip, wall, crate::BooleanOp::Union)
        .unwrap()
        .unwrap();
    let rim = find_edge(&part, Vec3::new(3.0, 0.0, 5.0));
    blend(&part, Blend::Round, &[rim], &[2.0], &[], Corners::Filled).unwrap();
    let foot = find_edge(&part, Vec3::new(0.0, 0.0, 5.0));
    let rolled = || {
        let copy = part.copy()?;
        blend(&copy, Blend::Chamfer, &[foot], &[1.5], &[], Corners::Filled)
    };
    let block = crate::make_box([-20.0, -20.0, -10.0], [40.0, 40.0, 10.0]).unwrap();
    let hole = crate::make_cylinder([0.0, 20.0, -30.0], 8.0, 60.0).unwrap();
    #[allow(clippy::disallowed_methods)] // the test part's own angle, not ops geometry
    let (s, c) = (0.5, 0.75f64.sqrt());
    let leaning = [
        [c, 0.0, -s, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [s, 0.0, c, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    hole.transform(&leaning).unwrap();
    let holed = crate::boolean::boolean(block, hole, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let leaning_rim = find_edge(&holed, Vec3::new(0.0, 12.0, 0.0));
    let _ = take_narrow_rim_chamfer();

    let runs = std::cell::Cell::new(0);
    let made = held_or_one_offset(
        Blend::Chamfer,
        &part,
        true,
        |_| Ok(false),
        || {
            runs.set(runs.get() + 1);
            if runs.get() == 1 {
                blend(
                    &holed,
                    Blend::Chamfer,
                    &[leaning_rim],
                    &[1.0],
                    &[],
                    Corners::Filled,
                )
                .unwrap();
                rolled().unwrap();
                return Err(Error::Argument);
            }
            Ok(())
        },
        || Ok(None),
    );
    assert_eq!((made, runs.get()), (Ok(()), 2));
    assert_eq!(take_narrow_rim_chamfer(), None);

    held_or_one_offset(
        Blend::Chamfer,
        &part,
        true,
        |_| Ok(false),
        || rolled().map(|_| ()),
        || Ok(None),
    )
    .unwrap();
    let [width, asked] = take_narrow_rim_chamfer().expect("the built chamfer's width");
    assert!(
        width < asked && (asked - 1.5).abs() < 1e-9,
        "{width} of {asked}"
    );
}

/// A box's top front edge, from (0, 0, 10) to (20, 0, 10), against another box with an edge
/// from (10, -5, 10) to (10, 5, 10): the two cross at each other's middle, and neither runs
/// along the other. Against the box itself the edge is named, by its place among those asked.
#[test]
fn an_edge_crossing_a_picked_edge_at_its_middle_does_not_leave_it_sharp() {
    let part = crate::make_box([0.0; 3], [20.0, 10.0, 10.0]).unwrap();
    let across = crate::make_box([10.0, -5.0, 5.0], [20.0, 10.0, 5.0]).unwrap();
    let [back, front] = [10.0, 0.0].map(|y| {
        measure_body("box_edge", &part, |k, b| {
            let q = Vec3::new(5.0, y, 10.0);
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
    assert_eq!(left_sharp(&part, &[front], &across).unwrap(), None);
    assert_eq!(
        left_sharp(&part, &[back, front], &part.copy().unwrap()).unwrap(),
        Some(0)
    );
    assert_eq!(left_sharp(&part, &[front], &part).unwrap(), Some(0));
}

/// Another call's edit of the body right after the picks' places were read, before the rims are
/// rounded on a copy: the places would name edges of the body as it was, so the blend is
/// refused for it. A bar's top rim and the foot of a post on it that touches that side.
#[test]
#[allow(clippy::disallowed_methods)] // finds the picks, not ops geometry
fn an_edit_after_the_places_were_read_refuses_rims_before_feet() {
    crate::session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied())
        .unwrap();
    let bar = crate::make_box([-25.0, -10.0, 0.0], [50.0, 20.0, 10.0]).unwrap();
    let post = crate::make_cylinder([5.0, 5.0, 0.0], 5.0, 20.0).unwrap();
    let body = crate::boolean::boolean(bar, post, crate::BooleanOp::Union)
        .unwrap()
        .unwrap();
    // the edges at the bar's top on the post's half: the long rim and the post's foot
    let picks = measure_body("top_edges", &body, |k, b| {
        let mut picks = Vec::new();
        for (i, e) in b.edge_list().to_vec().into_iter().enumerate() {
            let along = edge::interval(b, e)?;
            let Some(curve) = edge::curve(b, e)? else {
                continue;
            };
            let mut level = true;
            for s in [0.25, 0.5, 0.75] {
                let at = curve.evaluate_point(k, along.evaluate(s))?;
                level &= (at.z - 10.0).abs() < 1e-6 && at.y > -1e-6;
            }
            if level {
                picks.push(i);
            }
        }
        Ok(picks)
    })
    .unwrap();
    let each = vec![1.0; picks.len()];
    let asked = Asked {
        order: None,
        edges: &picks,
        each: &each,
        edge_turns: &[],
        split: SplitEnds::No,
    };
    let alone = body.copy().unwrap();
    assert!(
        rims_before_feet(&alone, asked, BlendOptions::default())
            .unwrap()
            .is_some(),
        "the rims are rounded first"
    );
    AFTER_RIM_PLACES.with(|c| {
        c.set(Some(|b| {
            with_body("the other edit", b, |_, _| Ok(())).unwrap();
        }));
    });
    let before = body.edits_now();
    assert_eq!(
        rims_before_feet(&body, asked, BlendOptions::default()),
        Err(Error::ChangedMeanwhile)
    );
    assert_eq!(body.edits_now(), before + 1, "only the other edit was kept");
}

/// If another edit mutates `body` while `crossing_in_turns` is building its turns on a copy,
/// `crossing_in_turns` must return `Error::ChangedMeanwhile` and keep the concurrent edit
/// instead of clobbering it with `body.take_from(&out)`.
#[test]
fn crossing_in_turns_refuses_to_overwrite_a_concurrent_edit() {
    let body = crate::make_box([0.0; 3], [10.0; 3]).unwrap();
    // Pick two disjoint edges of the box so both turns build cleanly.
    let picks = with_body("pick opposite edges", &body, |_, b| {
        let edges = b.edge_list().to_vec();
        let e0 = edges[0];
        let v0 = edge::vertices(b, e0, None)?;
        let other = edges
            .iter()
            .position(|&e| {
                let v = edge::vertices(b, e, None).unwrap_or_default();
                !v.iter().any(|x| v0.contains(x))
            })
            .unwrap();
        Ok(vec![0_usize, other])
    })
    .unwrap();
    let each = [1.0, 1.0];
    let asked = Asked {
        order: None,
        edges: &picks,
        each: &each,
        edge_turns: &[],
        split: SplitEnds::No,
    };
    let alone = body.copy().unwrap();
    assert!(
        crossing_in_turns(
            &alone,
            asked,
            Blend::Chamfer,
            BlendOptions::default(),
            &[[0, 1]],
            None
        )
        .unwrap()
        .is_some(),
        "crossing_in_turns should build the two disjoint edges"
    );
    AFTER_IN_TURNS_COPY.with(|c| {
        c.set(Some(|b| {
            with_body("concurrent edit", b, |_, _| Ok(())).unwrap();
        }));
    });
    assert_eq!(
        crossing_in_turns(
            &body,
            asked,
            Blend::Chamfer,
            BlendOptions::default(),
            &[[0, 1]],
            None
        ),
        Err(Error::ChangedMeanwhile)
    );
    assert_eq!(
        body.counts().unwrap(),
        [6, 12, 8],
        "the concurrent edit's body was not overwritten"
    );
}

/// Going through `blend_with` on two edges whose bands cross past their free ends reaches
/// `crossing_in_turns` inside `blend_routes`; a concurrent edit must propagate
/// `Error::ChangedMeanwhile` all the way out of `blend_with` instead of being swallowed.
#[test]
fn blend_with_crossing_in_turns_propagates_changed_meanwhile() {
    let block = crate::make_box([-30.0, -20.0, 0.0], [60.0, 40.0, 25.0]).unwrap();
    let ball = crate::make_sphere([0.0, 0.0, 12.5], 35.75).unwrap();
    let body = crate::boolean::boolean(block, ball, crate::BooleanOp::Intersect)
        .unwrap()
        .unwrap();
    let edge_near = |b: &Body, target: [f64; 3]| -> usize {
        let q = solidcore::Point3::new(target[0], target[1], target[2]);
        with_body("edge_near", b, |k, brep| {
            let mut best = (f64::INFINITY, 0_usize);
            for (i, &e) in brep.edge_list().iter().enumerate() {
                if let Ok(c) = solidcore::query::api_queries::edge_closest_point(k, brep, e, q) {
                    if c.closest.distance < best.0 {
                        best = (c.closest.distance, i);
                    }
                }
            }
            Ok(best.1)
        })
        .unwrap()
    };
    let picks = [
        edge_near(&body, [30.0, 0.0, 25.0]),
        edge_near(&body, [0.0, 20.0, 25.0]),
    ];
    let counts_before = body.counts().unwrap();
    // Control: without a concurrent edit, `blend_with` builds via `crossing_in_turns`.
    let alone = body.copy().unwrap();
    blend_with(
        &alone,
        Blend::Round,
        &picks,
        &[2.0],
        &[],
        Corners::Filled,
        BlendOptions::default(),
    )
    .expect("crossing rounds should build via crossing_in_turns");
    AFTER_IN_TURNS_COPY.with(|c| {
        c.set(Some(|b| {
            with_body("concurrent edit", b, |_, _| Ok(())).unwrap();
        }));
    });
    assert_eq!(
        blend_with(
            &body,
            Blend::Round,
            &picks,
            &[2.0],
            &[],
            Corners::Filled,
            BlendOptions::default(),
        ),
        Err(Error::ChangedMeanwhile)
    );
    assert_eq!(
        body.counts().unwrap(),
        counts_before,
        "concurrent edit body was not overwritten"
    );
}

/// A 28 x 20 x 7 base and a 28 x 6 x 9 wall: 3920 + 1512 = 5432 mm^3.
/// The R3 inside foot adds 28 * 9 * (1 - pi/4) = 252 - 63 pi mm^3.
/// `side` mirrors all the geometry; a caller can also swap the order of the loose pieces.
fn loose_piece_wall(side: f64) -> Body {
    let base_y = if side < 0.0 { -20.0 } else { 0.0 };
    let wall_y = if side < 0.0 { -6.0 } else { 0.0 };
    let base = crate::make_box([0.0, base_y, 0.0], [28.0, 20.0, 7.0]).unwrap();
    let wall = crate::make_box([0.0, wall_y, 7.0], [28.0, 6.0, 9.0]).unwrap();
    crate::boolean::boolean(base, wall, crate::BooleanOp::Union)
        .unwrap()
        .unwrap()
}

fn round_loose_piece_wall(body: &Body, side: f64) -> Result<Blended> {
    let picked =
        crate::pick::edges(body, &[[2.0, side * 6.0, 7.0]], 1e-8)?.map_err(|_| Error::Argument)?;
    blend(body, Blend::Round, &picked, &[3.0], &[], Corners::Filled)
}

/// Of 200 loose pieces only the r0.2 ball at section (0.4, 0.4) is reached:
/// its nearest distance to the R3 axis is 2.6 sqrt(2) - 0.2 > 3, so it is wholly
/// swallowed, and its centre is 0.4 from both original supports. The other 199 pieces
/// are boxes, each 0.5 * 0.75 * 1.5 = 9/16 mm^3, beyond x = 50. Thus the final
/// volume is 5684 - 63 pi + 199 * 9/16, in 200 solids. Only the united pair is
/// processed, then inserted into the untouched body once by a topology merge.
/// The first-round helper sends all 201 regions through the union tree, so this work
/// assertion fails even if its volume is right. Main instead counts the swallowed ball.
#[test]
fn a_fillet_reaches_one_of_many_loose_pieces_without_uniting_the_others() {
    crate::session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied())
        .unwrap();
    for side in [-1.0, 1.0] {
        let wall = loose_piece_wall(side);
        let mut pieces = vec![
            wall,
            crate::make_sphere([14.0, side * 6.4, 7.4], 0.2).unwrap(),
        ];
        for i in 0..199 {
            pieces.push(
                crate::make_box(
                    [50.0 + 2.0 * f64::from(i), side * 24.0, 12.0],
                    [0.5, 0.75, 1.5],
                )
                .unwrap(),
            );
        }
        if side > 0.0 {
            pieces.reverse();
        }
        let refs: Vec<_> = pieces.iter().collect();
        let body = crate::stitch::gather(&refs).unwrap();
        assert_eq!(body.solid_count().unwrap(), 201);
        let (made, apart) =
            crate::session::counted(solidcore::kernel::WorkCounters::apart_unions, || {
                round_loose_piece_wall(&body, side)
            });
        assert!(!made.unwrap().made.is_empty(), "side {side}: face log");
        assert_eq!(apart, 0, "side {side}: no union of untouched pieces");
        body.check_solid().unwrap();
        assert_eq!(body.solid_count().unwrap(), 200, "side {side}");
        let want = 5684.0 - 63.0 * std::f64::consts::PI + 199.0 * 9.0 / 16.0;
        assert!((body.volume(1e-8).unwrap() - want).abs() < 1e-5);
    }
}

/// The loose ball is inside the wall region's box, but in the fillet's empty quadrant:
/// section centre (2.25, 2.25), r0.2, distance to the R3 axis 0.75 sqrt(2) + 0.2 < 3.
/// It is clear of the wall and base before and after. The volume is the rounded wall's
/// 5684 - 63 pi plus 4 pi * 0.2^3 / 3 = 4 pi/375. No union is justified by the
/// box overlap: the first-round helper runs a boolean here, so its work count fails.
/// The sided D3/D2 chamfer is also clear (2.25/3 + 2.25/2 > 1, by a margin greater
/// than the ball radius). It adds 28 * 3 * 2 / 2 = 84, for volume 5516 + 4 pi/375,
/// and exercises a pass without the ordinary blend face log.
#[test]
fn a_loose_piece_with_a_meeting_box_but_a_clear_boundary_needs_no_union() {
    crate::session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied())
        .unwrap();
    for (side, sided) in [(-1.0, false), (1.0, false), (-1.0, true), (1.0, true)] {
        let wall = loose_piece_wall(side);
        let ball = crate::make_sphere([14.0, side * 8.25, 9.25], 0.2).unwrap();
        let pieces = if side < 0.0 {
            [&wall, &ball]
        } else {
            [&ball, &wall]
        };
        let body = crate::stitch::gather(&pieces).unwrap();
        let (made, booleans) =
            crate::session::counted(solidcore::kernel::WorkCounters::booleans, || {
                if sided {
                    let picked = crate::pick::edges(&body, &[[2.0, side * 6.0, 7.0]], 1e-8)?
                        .map_err(|_| Error::Argument)?;
                    chamfer_sides_facing(
                        &body,
                        &picked,
                        3.0,
                        ChamferSecond::Distance(2.0),
                        [0.0, 0.0, 1.0],
                    )
                } else {
                    round_loose_piece_wall(&body, side).map(|_| ())
                }
            });
        made.unwrap();
        assert_eq!(booleans, 0, "side {side}: boxes alone justify no boolean");
        body.check_solid().unwrap();
        assert_eq!(body.solid_count().unwrap(), 2, "side {side}");
        let bare = if sided {
            5516.0
        } else {
            5684.0 - 63.0 * std::f64::consts::PI
        };
        let want = bare + 4.0 * std::f64::consts::PI / 375.0;
        assert!((body.volume(1e-8).unwrap() - want).abs() < 1e-5);
    }
}

/// The wall, a loose r0.2 ball and a clear 2*0.25*0.25 box. `reached` puts the
/// ball at section (0.4,0.4), swallowed by R3 since 2.6 sqrt(2)-0.2 > 3.
/// Otherwise its section is (2.25,2.25), clear since 0.75 sqrt(2)+0.2 < 3.
/// The box is beyond the wall's end and contributes 1/8. Turning cycles XYZ and swaps
/// the operand order as well; `side` mirrors Y.
fn material_union_fixture(side: f64, turned: bool, reached: bool) -> (Body, [f64; 3]) {
    let wall = loose_piece_wall(side);
    let offset = if reached { 0.4 } else { 2.25 };
    let ball = crate::make_sphere([14.0, side * (6.0 + offset), 7.0 + offset], 0.2).unwrap();
    let clear = crate::make_box([35.0, side * 24.0, 12.0], [2.0, 0.25, 0.25]).unwrap();
    if turned {
        let cycle = [
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        for piece in [&wall, &ball, &clear] {
            piece.transform(&cycle).unwrap();
        }
    }
    let pieces = if turned {
        [&clear, &ball, &wall]
    } else {
        [&wall, &ball, &clear]
    };
    let foot = if turned {
        [7.0, 2.0, side * 6.0]
    } else {
        [2.0, side * 6.0, 7.0]
    };
    (crate::stitch::gather(&pieces).unwrap(), foot)
}

/// A failed union is no evidence of overlap. The clear fixture above builds today
/// with volume 5432 + 28*9*(1-pi/4) + 4*pi*0.2^3/3 + 1/8,
/// or 5684.125 - 63*pi + 4*pi/375, in three solids. No natural union failure is
/// established for it: the crate's test-only failure seam leaves the contact
/// unresolved and fails the union after editing its private operand. Every face,
/// including the fillet and both neighbours, must match the ordinary successful blend.
/// Before the repair `done` refuses instead, even though this geometry is clear.
#[test]
fn an_unproved_failed_union_keeps_the_fillet_and_every_face() {
    use crate::boolean::{MaterialUnionTest, MATERIAL_UNION_TEST};

    crate::session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied())
        .unwrap();
    for (side, turned) in [(-1.0, false), (1.0, true)] {
        let (reference, foot) = material_union_fixture(side, turned, false);
        let picks = crate::pick::edges(&reference, &[foot], 1e-8)
            .unwrap()
            .unwrap();
        let ordinary = blend(
            &reference,
            Blend::Round,
            &picks,
            &[3.0],
            &[],
            Corners::Filled,
        )
        .unwrap();
        assert!(!ordinary.made.is_empty());
        let expected = reference.to_record().unwrap().0;
        let (body, foot) = material_union_fixture(side, turned, false);
        let picks = crate::pick::edges(&body, &[foot], 1e-8).unwrap().unwrap();
        MATERIAL_UNION_TEST.with(|test| test.set(Some(MaterialUnionTest::Unproved)));
        let made = blend(&body, Blend::Round, &picks, &[3.0], &[], Corners::Filled);
        let unused = MATERIAL_UNION_TEST.with(std::cell::Cell::take);
        assert!(
            unused.is_none(),
            "the failing union must have been attempted"
        );
        assert_eq!(made.unwrap().made.len(), ordinary.made.len());
        assert_eq!(body.to_record().unwrap().0, expected);
        body.check_solid().unwrap();
        assert_eq!(body.solid_count().unwrap(), 3);
        let want = 5684.125 - 63.0 * std::f64::consts::PI + 4.0 * std::f64::consts::PI / 375.0;
        assert!((body.volume(1e-8).unwrap() - want).abs() < 1e-5);
        measure_body("material provenance", &body, |_, b| {
            assert!(!crate::boolean::has_material_contacts(b));
            assert!(b.face_list().iter().all(|&f| b
                .entity_attributes(EntityRef::Face(f))
                .iter()
                .all(|(_, a)| a.attribute_id() != UNITED_FACE_ID)));
            Ok(())
        })
        .unwrap();
    }
}

/// The reached fixture has the same input volume, 5432.125 + 4*pi/375, with the
/// ball clear of both original supports. R3 swallows the ball, so a successful
/// result would be 5684.125 - 63*pi, in two solids. With contact proved, a failed
/// union must refuse and leave every input face and edge as it was. This guards
/// the required refusal while the unproved-error policy changes beside it.
#[test]
fn a_proved_failed_union_refuses_the_fillet_and_keeps_the_input() {
    use crate::boolean::{MaterialUnionTest, MATERIAL_UNION_TEST};

    crate::session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied())
        .unwrap();
    for (side, turned) in [(-1.0, false), (1.0, true)] {
        let (body, foot) = material_union_fixture(side, turned, true);
        let before = body.to_record().unwrap().0;
        let picks = crate::pick::edges(&body, &[foot], 1e-8).unwrap().unwrap();
        MATERIAL_UNION_TEST.with(|test| test.set(Some(MaterialUnionTest::Proved)));
        let made = blend(&body, Blend::Round, &picks, &[3.0], &[], Corners::Filled);
        let unused = MATERIAL_UNION_TEST.with(std::cell::Cell::take);
        assert!(
            unused.is_none(),
            "the failing union must have been attempted"
        );
        assert_eq!(
            made,
            Err(Error::Refused {
                operation: "blend",
                reason: "could not unite the pieces reached by the blend",
            })
        );
        assert_eq!(body.to_record().unwrap().0, before);
        body.check_solid().unwrap();
        assert_eq!(body.solid_count().unwrap(), 3);
        let want = 5432.125 + 4.0 * std::f64::consts::PI / 375.0;
        assert!((body.volume(1e-8).unwrap() - want).abs() < 1e-5);
    }
}

/// A unit cube already sits on the base, with its nearest side 6 mm from the wall's foot:
/// it meets the base before the R3 round, and the round never reaches its face. Lowering
/// it by 0.25 instead gives a pre-existing overlap. The input's two-region decomposition
/// is preserved as on main: the sum 5684 - 63 pi + 1, including its old common material.
/// The first-round helper unites that pre-existing contact/overlap and fails the region-count
/// and work assertions. The blend must not repair unrelated contacts in its input.
#[test]
fn a_blend_keeps_a_contact_that_was_already_in_its_input() {
    crate::session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied())
        .unwrap();
    for (side, z) in [(-1.0, 7.0), (1.0, 7.0), (-1.0, 6.75), (1.0, 6.75)] {
        let wall = loose_piece_wall(side);
        let cube_y = if side < 0.0 { -13.0 } else { 12.0 };
        let cube = crate::make_box([8.0, cube_y, z], [1.0; 3]).unwrap();
        let pieces = if side < 0.0 {
            [&wall, &cube]
        } else {
            [&cube, &wall]
        };
        let body = crate::stitch::gather(&pieces).unwrap();
        let (made, booleans) =
            crate::session::counted(solidcore::kernel::WorkCounters::booleans, || {
                round_loose_piece_wall(&body, side)
            });
        made.unwrap();
        assert_eq!(booleans, 0, "side {side}: pre-existing contact");
        assert_eq!(body.solid_count().unwrap(), 2, "side {side}");
        let want = 5685.0 - 63.0 * std::f64::consts::PI;
        assert!((body.volume(1e-8).unwrap() - want).abs() < 1e-5);
    }
}

/// The wall has volume 5432. Its R3 round adds 28 * 3^2 * (1 - pi/4), so the
/// filled wall has volume 5684 - 63 pi. A ball of radius 0.2 at section (0.4, 0.4)
/// is swallowed: 2.6 sqrt(2) - 0.2 > 3, and both supports are at least 0.2 away.
/// A neighbouring 0.2 cube occupies [2.2, 2.4]^2 in section. Its farthest corner
/// from the rolling axis is 0.8 sqrt(2) < 3, so it stays wholly in the empty quadrant.
/// The final volume is therefore 5684 - 63 pi + 0.2^3, in two solids. Each cube face
/// must keep its geometry and history even though the swallowed ball forces a union.
/// Before the fix the swallowed shell contaminates the filled region's boundary selection,
/// and the result fails the solid check (as the measured swallowed-ball cases do).
/// Mirroring Y, cycling XYZ and reversing the operands preserve this derivation.
#[test]
fn an_inside_round_swallows_a_ball_and_keeps_a_clear_pieces_faces() {
    use crate::history::{recorded, Change, FaceOrigin, Made};

    crate::session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied())
        .unwrap();
    for (side, turned, swapped) in [
        (-1.0, false, false),
        (1.0, false, true),
        (-1.0, true, true),
        (1.0, true, false),
    ] {
        let wall = loose_piece_wall(side);
        let ball = crate::make_sphere([14.0, side * 6.4, 7.4], 0.2).unwrap();
        let cube_y = if side < 0.0 { -8.4 } else { 8.2 };
        let clear = crate::make_box([14.0, cube_y, 9.2], [0.2; 3]).unwrap();
        if turned {
            let cycle = [
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ];
            for piece in [&wall, &ball, &clear] {
                piece.transform(&cycle).unwrap();
            }
        }
        let (cube, _) = clear.to_record().unwrap();
        let pieces = if swapped {
            [&clear, &ball, &wall]
        } else {
            [&wall, &ball, &clear]
        };
        let body = crate::stitch::gather(&pieces).unwrap();
        let (before, order) = body.to_record().unwrap();
        let kept: Vec<_> = before
            .faces
            .iter()
            .enumerate()
            .filter(|(_, face)| {
                cube.faces
                    .iter()
                    .any(|f| f.parameters() == face.parameters())
            })
            .map(|(i, _)| i)
            .collect();
        assert_eq!(kept.len(), 6);
        let foot = if turned {
            [7.0, 2.0, side * 6.0]
        } else {
            [2.0, side * 6.0, 7.0]
        };
        let picked = crate::pick::edges(&body, &[foot], 1e-8).unwrap().unwrap();
        let history = recorded(&body, &order, Made::Plain, || {
            blend(&body, Blend::Round, &picked, &[3.0], &[], Corners::Filled).map(|_| ())
        })
        .unwrap();
        body.check_solid().unwrap();
        assert_eq!(body.solid_count().unwrap(), 2);
        let want = 5684.0 - 63.0 * std::f64::consts::PI + 0.2 * 0.2 * 0.2;
        assert!((body.volume(1e-8).unwrap() - want).abs() < 1e-5);
        let (after, _) = body.to_record().unwrap();
        for (at, edge) in before.edges.iter().enumerate() {
            if edge.uses.iter().any(|u| kept.contains(&(u.face as usize))) {
                assert_eq!(
                    history.edges.iter().filter(|from| **from == [at]).count(),
                    1
                );
            }
        }
        for face in kept {
            let copies: Vec<_> = history
                .faces
                .iter()
                .enumerate()
                .filter(|(_, f)| f.origins == [FaceOrigin::Face(face)])
                .collect();
            assert_eq!(copies.len(), 1);
            let (at, origin) = copies[0];
            assert_eq!(origin.change, Change::Kept);
            assert_eq!(
                after.faces[at].parameters(),
                before.faces[face].parameters()
            );
        }
    }
}

/// Join a loose box to the wall, blend last, and check an unreached box's complete history.
/// The loose corner and dimensions use (x, outward from the foot, above the foot).
fn check_reached_box_and_clear_neighbour(
    placement: (f64, bool, bool),
    kind: Blend,
    size: f64,
    corner: [f64; 3],
    dimensions: [f64; 3],
    want: f64,
) {
    use crate::history::{recorded, Change, FaceOrigin, Made};

    let (side, turned, swapped) = placement;
    let label = format!("{kind:?}, side {side}, turned {turned}, swapped {swapped}");
    let wall = loose_piece_wall(side);
    let y = if side < 0.0 {
        -6.0 - corner[1] - dimensions[1]
    } else {
        6.0 + corner[1]
    };
    let reached = crate::make_box([corner[0], y, 7.0 + corner[2]], dimensions).unwrap();
    let clear_y = if side < 0.0 { -10.25 } else { 10.0 };
    let clear = crate::make_box([22.0, clear_y, 13.5], [2.0, 0.25, 0.25]).unwrap();
    if turned {
        let cycle = [
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        for piece in [&wall, &reached, &clear] {
            piece.transform(&cycle).unwrap();
        }
    }
    let (neighbour, _) = clear.to_record().unwrap();
    let (first, second) = if swapped {
        (reached, wall)
    } else {
        (wall, reached)
    };
    let body = crate::boolean::boolean(first, second, crate::BooleanOp::Union)
        .unwrap()
        .unwrap();
    let body = crate::boolean::boolean(body, clear, crate::BooleanOp::Union)
        .unwrap()
        .unwrap();
    assert_eq!(body.solid_count().unwrap(), 3, "{label}: input");
    let (before, order) = body.to_record().unwrap();
    let kept: Vec<_> = before
        .faces
        .iter()
        .enumerate()
        .filter(|(_, face)| {
            neighbour
                .faces
                .iter()
                .any(|f| f.parameters() == face.parameters())
        })
        .map(|(i, _)| i)
        .collect();
    assert_eq!(kept.len(), 6, "{label}: neighbour faces");
    let foot = if turned {
        [7.0, 2.0, side * 6.0]
    } else {
        [2.0, side * 6.0, 7.0]
    };
    let picked = crate::pick::edges(&body, &[foot], 1e-8).unwrap().unwrap();
    let history = recorded(&body, &order, Made::Plain, || {
        let made = blend(&body, kind, &picked, &[size], &[], Corners::Filled)?;
        assert_eq!(made.dropped, [false], "{label}");
        assert!(!made.made.is_empty(), "{label}: made faces");
        Ok(())
    })
    .unwrap_or_else(|e| panic!("{label}: {e:?}"));
    body.check_solid().unwrap();
    assert_eq!(body.solid_count().unwrap(), 2, "{label}: result");
    let got = body.volume(1e-8).unwrap();
    assert!((got - want).abs() < 1e-5, "{label}: {got}, want {want}");
    let (after, _) = body.to_record().unwrap();
    assert_eq!(history.faces.len(), after.faces.len(), "{label}");
    assert_eq!(history.edges.len(), after.edges.len(), "{label}");
    for (at, edge) in before.edges.iter().enumerate() {
        if edge.uses.iter().any(|u| kept.contains(&(u.face as usize))) {
            let copies: Vec<_> = history
                .edges
                .iter()
                .filter(|from| from.contains(&at))
                .collect();
            assert_eq!(copies.len(), 1, "{label}: edge {at}");
            assert_eq!(copies[0].as_slice(), &[at], "{label}: edge {at} origins");
        }
    }
    for face in kept {
        let copies: Vec<_> = history
            .faces
            .iter()
            .enumerate()
            .filter(|(_, f)| f.origins.contains(&FaceOrigin::Face(face)))
            .collect();
        assert_eq!(copies.len(), 1, "{label}: face {face}");
        let (at, origin) = copies[0];
        assert_eq!(origin.origins, [FaceOrigin::Face(face)], "{label}");
        assert_eq!(origin.change, Change::Kept, "{label}");
        assert_eq!(
            after.faces[at].parameters(),
            before.faces[face].parameters()
        );
    }
}

/// A measured loose-box failure, with an independent circle-segment volume oracle.
/// The 40*30*10 base and 40*10*12 wall hold 16800. R3 adds 40*(9-9*pi/4),
/// giving 17160-90*pi. Let u measure outward from the foot and v upward. In
/// rolling-axis coordinates a=3-u, b=3-v, the box has a=[1.4345...,2.1573...],
/// b=[1.6074...,2.4618...]. Only its far corner lies outside the radius-3 disk.
/// At `b=b_max` the circle crosses at `a0=sqrt(9-b_max^2)`, strictly inside the
/// a interval; at `a=a_max` it crosses strictly inside the b interval. The common
/// area with the fill is `b_max*(a_max-a0) - integral_a0^a_max sqrt(9-a^2) da`.
/// The antiderivative is (a*sqrt(9-a^2)+9*asin(a/3))/2. Multiply by the box's
/// length and subtract from its whole volume before adding the rounded wall.
/// These dimensions are the supplied measured program's first failing box;
/// its reported Join-last volume is not used as an expected value.
#[allow(clippy::disallowed_methods)] // closed-form volume oracle, not ops geometry
fn check_measured_loose_box_round() {
    let base = crate::make_box([0.0, -30.0, 0.0], [40.0, 30.0, 10.0]).unwrap();
    let wall = crate::make_box([0.0, -10.0, 10.0], [40.0, 10.0, 12.0]).unwrap();
    let wall = crate::boolean::boolean(base, wall, crate::BooleanOp::Union)
        .unwrap()
        .unwrap();
    let corner = [21.598062036099336, -11.565479323499275, 10.538179609621865];
    let dimensions = [4.693405900536787, 0.7227757463486171, 0.854375];
    let loose = crate::make_box(corner, dimensions).unwrap();
    let body = crate::boolean::boolean(wall, loose, crate::BooleanOp::Union)
        .unwrap()
        .unwrap();
    assert_eq!(body.solid_count().unwrap(), 2);
    let picked = crate::pick::edges(&body, &[[3.0, -10.0, 10.0]], 1e-8)
        .unwrap()
        .unwrap();
    blend(&body, Blend::Round, &picked, &[3.0], &[], Corners::Filled).unwrap();
    body.check_solid().unwrap();
    assert_eq!(body.solid_count().unwrap(), 1);

    let a_max = 3.0 + corner[1] + 10.0 + dimensions[1];
    let b_max = 3.0 - (corner[2] - 10.0);
    let a0 = (9.0_f64 - b_max * b_max).sqrt();
    assert!(a_max - dimensions[1] < a0 && a0 < a_max);
    let b0 = (9.0_f64 - a_max * a_max).sqrt();
    assert!(b_max - dimensions[2] < b0 && b0 < b_max);
    let primitive =
        |a: f64| (a * (9.0_f64 - a * a).sqrt() + 9.0 * solidcore::math::det::asin(a / 3.0)) / 2.0;
    let common = b_max * (a_max - a0) - (primitive(a_max) - primitive(a0));
    assert!(common > 0.0 && common < dimensions[1] * dimensions[2]);
    let want = 17160.0 - 90.0 * std::f64::consts::PI
        + dimensions[0] * (dimensions[1] * dimensions[2] - common);
    let got = body.volume(1e-8).unwrap();
    assert!(
        (got - want).abs() < 1e-5,
        "measured box: {got}, want {want}"
    );
}

/// Starts with the measured loose-box failure above, then checks shape and placement variants.
/// The block and wall hold 28*20*7 + 28*6*9 = 5432 mm^3. The R5 inside round
/// adds 28*(25 - 25*pi/4), giving 6132 - 175*pi. The loose box is 6*1*1,
/// with section u,v in [1,2]. Relative to the rolling axis (5,5), its section
/// is [3,4]^2. The fill occupies the part outside the radius-5 disk. Its common
/// area is `A = 1 - integral_3^4(sqrt(25-x^2)-3) dx`
/// = 4 - 25*pi/4 + 25*asin(3/5): the antiderivative is
/// (x*sqrt(25-x^2) + 25*asin(x/5))/2 and both endpoint products equal 12.
/// Thus the union has 6132 - 175*pi + 6*(1-A) mm^3 before the clear neighbour.
/// A chord of 5*sqrt(2) makes the same round. The neighbour contributes 2/16 = 1/8:
/// u in [4,4.25], v in [6.5,6.75], with distance at most sqrt(1+1.75^2) < 5
/// from the axis, so it stays in the empty quadrant with its original faces and edges.
/// Skipping this union would leave two overlapping pieces and an excess 6*A.
/// Mirrors, a cyclic rotation and exchanged operands keep this answer.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form volume oracle, not ops geometry
fn inside_blends_unite_reached_boxes_and_keep_clear_neighbours() {
    crate::session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied())
        .unwrap();
    check_measured_loose_box_round();
    let pi = std::f64::consts::PI;
    let common = 4.0 - 25.0 * pi / 4.0 + 25.0 * solidcore::math::det::asin(3.0 / 5.0);
    let want = 6132.0 - 175.0 * pi + 6.0 * (1.0 - common) + 0.125;
    for placement in [
        (-1.0, false, false),
        (1.0, false, true),
        (-1.0, true, true),
        (1.0, true, false),
    ] {
        check_reached_box_and_clear_neighbour(
            placement,
            Blend::Round,
            5.0,
            [8.0, 1.0, 1.0],
            [6.0, 1.0, 1.0],
            want,
        );
    }
    check_reached_box_and_clear_neighbour(
        (-1.0, false, true),
        Blend::Chord,
        5.0 * std::f64::consts::SQRT_2,
        [8.0, 1.0, 1.0],
        [6.0, 1.0, 1.0],
        want,
    );
}

/// The same wall's inside D3 chamfer adds 28*3^2/2 = 126, giving 5558 mm^3.
/// The loose slab spans x=-2..30 and section u,v=[1/2,6]: it is clear of both
/// supports, protrudes past both ends of the chamfer and past both section rails.
/// Its volume is 32*(11/2)^2 = 968. Its common section with the added triangle
/// u+v <= 3 is (3-1/2-1/2)^2/2 = 2, over the wall's 28 mm run. The result is
/// 5558 + 968 - 28*2 + 1/8 = 6470.125 mm^3 in two solids. The 1/8 neighbour
/// above has u+v >= 10.5, so the chamfer cannot reach it. All slab face centres
/// are outside the triangle: even a near side has 1/2 + 13/4 > 3, and its end
/// caps are outside x=0..28. A bounded centre-witness search need not find contact;
/// skipping an undecided answer here would leave 56 mm^3 counted twice.
fn check_a_slab_protruding_past_several_sides(placement: (f64, bool, bool)) {
    crate::session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied())
        .unwrap();
    let (side, turned, _) = placement;
    let wall = loose_piece_wall(side);
    let slab_y = if side < 0.0 { -12.0 } else { 6.5 };
    let slab = crate::make_box([-2.0, slab_y, 7.5], [32.0, 5.5, 5.5]).unwrap();
    if turned {
        let cycle = [
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        for piece in [&wall, &slab] {
            piece.transform(&cycle).unwrap();
        }
    }
    // Before blending, the slab clears the base and upright by 1/2 mm each.
    // The gap is the minimum of those clearances, despite overlapping body boxes.
    assert!(!wall.meets(&slab, 1e-5).unwrap());
    assert!(!slab.meets(&wall, 1e-5).unwrap());
    check_reached_box_and_clear_neighbour(
        placement,
        Blend::Chamfer,
        3.0,
        [-2.0, 0.5, 0.5],
        [32.0, 5.5, 5.5],
        6470.125,
    );
}

/// The slab/triangle derivation in `check_a_slab_protruding_past_several_sides`
/// gives 6470.125 mm^3, in two solids, with the clear neighbour's history unchanged.
/// The measured unfixed case silently skips the unresolved input pair and leaves three.
#[test]
fn an_inside_chamfer_unites_a_protruding_slab_and_keeps_a_clear_neighbour() {
    check_a_slab_protruding_past_several_sides((-1.0, false, false));
}

/// Mirroring Y, cycling XYZ and swapping wall/slab leave the same 56 mm^3 overlap
/// and the same clear neighbour. The unresolved input guard must not depend on axes
/// or operand order; without the repair it can again skip the required union.
#[test]
fn a_turned_mirrored_chamfer_unites_a_protruding_slab_with_swapped_operands() {
    check_a_slab_protruding_past_several_sides((1.0, true, true));
}

#[test]
fn a_selected_run_out_keeps_its_build_failure() {
    let unbuilt = |()| Ok(None);
    assert!(matches!(
        run_out_if_planned(Ok(Some(())), unbuilt),
        Err(Error::Empty)
    ));
    assert!(matches!(
        run_out_if_planned(Ok(Some(())), |()| Err(Error::NotSolid)),
        Err(Error::NotSolid)
    ));
    assert!(matches!(
        run_out_if_planned(Ok(Some(())), |()| Ok(Some(Blended {
            dropped: vec![false],
            holes: Vec::new(),
            made: vec![3],
        }))),
        Ok(Some(blend)) if blend.made == [3]
    ));
}

#[test]
fn an_inconclusive_run_out_probe_leaves_the_session_its_turn_unless_stopped() {
    let unused = |()| Err(Error::NotSolid);
    assert!(matches!(run_out_if_planned(Ok(None), unused), Ok(None)));
    assert!(matches!(
        run_out_if_planned(Err(Error::Argument), unused),
        Ok(None)
    ));
    assert!(matches!(
        run_out_if_planned(Err(Error::Cancelled), unused),
        Err(Error::Cancelled)
    ));
    let fuel = Error::OutOfFuel {
        op: "blend_running_out",
        spent: 8,
        limit: 8,
    };
    assert!(matches!(
        run_out_if_planned(Err(fuel), unused),
        Err(Error::OutOfFuel {
            spent: 8,
            limit: 8,
            ..
        })
    ));
    assert!(matches!(
        run_out_if_planned(Err(Error::ChangedMeanwhile), unused),
        Err(Error::ChangedMeanwhile)
    ));
}

/// #42324: a curvature round is not tried a second time with the vertices of smooth touching
/// edges set apart, as chamfers are not. The second try is only for rounds.
///
/// The pipe foot touching the circle under a dome is a chain that `touches_smooth_edges` finds.
/// Its curvature round is refused, and the second pass is not run. Without the skip, the
/// second pass would run once and still leave the round refused.
#[test]
fn curvature_rounds_skip_the_touches_apart_second_try() {
    use crate::affine::{rotation, then, translation};
    use crate::boolean::boolean;
    use crate::{make_cylinder, make_sphere, BooleanOp};
    use solidcore::query::api_queries::edge_closest_point;
    use solidcore::Vec3;

    assert!(Section::Chamfer {
        sizes: &[],
        along: &[]
    }
    .skips_touches_apart());
    assert!(Section::Curvature(&[1.0]).skips_touches_apart());
    for (what, section) in [
        ("round", Section::Round(&[1.0])),
        ("chord", Section::Chord(&[1.0])),
        ("variable", Section::Variable(1.0)),
        (
            "conic",
            Section::Conic {
                sizes: &[],
                along: &[],
            },
        ),
    ] {
        assert!(!section.skips_touches_apart(), "{what}");
    }

    crate::session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied())
        .unwrap();
    let wall = make_cylinder([0.0; 3], 20.0, 30.0).unwrap();
    let ball = make_sphere([0.0, 0.0, 30.0], 20.0).unwrap();
    let tank = boolean(wall, ball, BooleanOp::Union).unwrap().unwrap();
    let pipe = make_cylinder([0.0; 3], 5.0, 59.0).unwrap();
    let along = then(
        &rotation([0.0; 3], [0.0, 1.0, 0.0], std::f64::consts::FRAC_PI_2).unwrap(),
        &translation([0.0, 0.0, 35.0]).unwrap(),
    )
    .unwrap();
    pipe.transform(&along).unwrap();
    let part = boolean(tank, pipe, BooleanOp::Union).unwrap().unwrap();
    // A point on the pipe foot, 2 radians from the pipe's highest point:
    // y = 5 sin 2, z = 30 + 5 - 5 cos 2, x = sqrt(20^2 - y^2 - (z - 30)^2).
    let point = Vec3::new(18.1436671644032, 4.546487134128409, 37.08073418273571);
    let brep = part.copy().unwrap().into_inner();
    let (edge, distance) = brep
        .edge_list()
        .iter()
        .enumerate()
        .map(|(i, &e)| {
            let d = edge_closest_point(&Kernel::default(), &brep, e, point)
                .unwrap()
                .closest
                .distance;
            (i, d)
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap();
    assert!(
        distance < 1e-4,
        "the foot edge is {distance} from the point"
    );
    let mut probe = part.copy().unwrap().into_inner();
    assert!(touches_smooth_edges(
        &Kernel::default(),
        &mut probe,
        &[brep.edge_list()[edge]],
        SMOOTH_TOUCH_DEG,
    )
    .unwrap());
    let _ = take_touches_apart_runs();
    let refused = blend_with(
        &part,
        Blend::Curvature,
        &[edge],
        &[2.0],
        &[],
        Corners::Filled,
        BlendOptions::default(),
    );
    assert!(refused.is_err(), "{refused:?}");
    assert_eq!(take_touches_apart_runs(), 0);
}
