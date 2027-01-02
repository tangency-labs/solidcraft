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

/// A round's record whose net is a rounding off the one proved when it was built (a body's
/// arrays divide its points by their weights, and the reader multiplies them back) is read
/// without proving the round's spans again: their certificates are about its definition, and the
/// net's own distance is taken again (tangency-labs/solidcraft#11848, a round proved three times
/// over). A reader that shares no certificates proves every span, and a net that is not the
/// definition's is refused by both.
#[test]
fn a_rounds_net_a_rounding_off_is_read_on_the_spans_proved_before() {
    use solidcore::kernel::{UpstreamFixes, WorkCounters};
    use solidcore_record::brep::{Brep as Record, Surface};
    use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};
    let fixes = || crate::session::set_thread_fixes(UpstreamFixes::NAMES.iter().copied()).unwrap();
    fixes();
    let at = |x, y| Vec2::new(x, y);
    let line = |a, b| Seg2::Line { a, b };
    let wave = Seg2::Cubic {
        p0: at(30.0, 12.0),
        p1: at(20.0, 22.0),
        p2: at(10.0, 6.0),
        p3: at(0.0, 14.0),
    };
    let outline = Region2 {
        outer: Loop2 {
            segs: vec![
                line(at(0.0, 0.0), at(30.0, 0.0)),
                line(at(30.0, 0.0), at(30.0, 12.0)),
                wave,
                line(at(0.0, 14.0), at(0.0, 0.0)),
            ],
        },
        holes: vec![],
    };
    let part = crate::prism::extrude_planar_regions(&Plane::XY, &[outline], 0.0, 8.0).unwrap();
    // the cubic's middle, on the top
    let edge = crate::ball_corner_tests::edge_at(&part, [15.0, 13.75, 8.0]);
    let record = crate::session::certifying(true, || {
        blend(&part, Blend::Round, &[edge], &[1.5], &[], Corners::Filled).unwrap();
        part.to_record().unwrap().0
    });
    // the round's net with `by` done to the first coordinate of one of its points in seven
    let with = |by: fn(f64) -> f64| {
        let mut out: Record = record.clone();
        let mut moved = 0;
        for f in &mut out.faces {
            if !matches!(f.surface, Surface::Blend { .. }) {
                continue;
            }
            let Some(Surface::RationalSpline { homogeneous, .. }) = f.nurbs.as_deref_mut() else {
                panic!("a circular round's net has weights");
            };
            for p in homogeneous.iter_mut().flatten().step_by(7) {
                p[0] = by(p[0]);
                moved += 1;
            }
        }
        assert!(moved > 3, "{moved}");
        out
    };
    // whether `r` is read, and how many of the round's spans that proves
    let read_at = |r: &Record, certify: bool| {
        crate::session::certifying(certify, || {
            crate::session::counted(WorkCounters::blend_spans_recertified, || {
                Body::from_record(r, true).is_ok()
            })
        })
    };
    let read = |r: &Record| read_at(r, true);
    let nudged = with(|x| f64::from_bits(x.to_bits() ^ 1));
    let far = with(|x| x + 1e-3);
    let elsewhere_at = |r: &Record, certify: bool| {
        std::thread::scope(|s| {
            s.spawn(|| {
                fixes();
                read_at(r, certify)
            })
            .join()
            .unwrap()
        })
    };
    let elsewhere = |r: &Record| elsewhere_at(r, true);
    let (taken, whole) = elsewhere(&nudged);
    assert!(taken && whole > 1, "{whole} spans");
    // (the few spans proved on pieces of the longer one they are halves of are proved again)
    let (taken, again) = read(&nudged);
    assert!(taken && 4 * again < whole, "{again} of {whole} spans");
    assert!(!read(&far).0);
    assert!(!elsewhere(&far).0);
    // with "Certify geometry" off the stated bound is taken as it is: nothing is proved, and so
    // nothing refused, whether spans of the round are known or not
    for r in [&nudged, &far] {
        assert_eq!(read_at(r, false), (true, 0));
        assert_eq!(elsewhere_at(r, false), (true, 0));
    }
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

/// #11848: a round along an edge that runs into a tight bend is proved without cutting every span
/// beside the bend into 64 pieces, round after round.
///
/// A pocket whose side is one cubic, from (5, 0) to (70.9, -44.5), its last control point 0.1 mm
/// from the one before. The cubic turns back in curvature halfway, where it is stored as two edges.
/// The round runs along the second, 23.9 mm long, up to the tight end. A piece of the edge of length
/// `l` loses `(1 - pi / 4) r^2 l` to a round, 5.14 mm³ in all; what the bend and the round's two ends
/// add is under a hundredth of that. The proof takes 1,149 pieces; it took 3,814, most on halves of
/// spans that no 64 pieces had proved.
#[test]
fn a_round_into_a_tight_bend_is_proved_on_few_pieces() {
    use solidcore::kernel::WorkCounters;
    use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};
    let at = |x: f64, y: f64| Vec2::new(x, y);
    let [from, low_from, low_to, to] = [
        at(5.0, 0.0),
        at(5.0, -54.0),
        at(70.9, -54.0),
        at(70.9, -44.5),
    ];
    let side = Seg2::Cubic {
        p0: to,
        p1: at(70.82, -44.44),
        p2: at(39.7, -24.3),
        p3: from,
    };
    let line = |a, b| Seg2::Line { a, b };
    let pocket = Region2 {
        outer: Loop2 {
            segs: vec![
                side,
                line(from, low_from),
                line(low_from, low_to),
                line(low_to, to),
            ],
        },
        holes: vec![],
    };
    let pocket = crate::prism::extrude_planar_regions(&Plane::XY, &[pocket], 0.0, 12.0).unwrap();
    let plate = crate::make_box([-80.0, -80.0, 0.0], [160.0, 160.0, 12.0]).unwrap();
    let part = crate::boolean::boolean(plate, pocket, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let sharp = part.volume(1e-8).unwrap();
    // a point of that edge: the cubic a quarter of the way from its tight end
    let edge = crate::ball_corner_tests::edge_at(&part, [65.4490625, -40.93875, 12.0]);
    let (rounded, pieces) = crate::session::certifying(true, || {
        crate::session::counted(WorkCounters::blend_certificate_pieces, || {
            blend(&part, Blend::Round, &[edge], &[1.0], &[], Corners::Filled)
        })
    });
    rounded.unwrap();
    assert!(part.check(crate::CheckLevel::All).unwrap().is_valid());
    let lost = sharp - part.volume(1e-8).unwrap();
    assert!((lost - 5.14).abs() < 0.05, "{lost}");
    assert!(pieces < 2_000, "{pieces}");
}

/// [`counting_kept_steps`] keeps the count of a round that ends on a far edge, and puts back the
/// one of a round that keeps none: on a bar with faces 10 and 5 wide beside the edge, a round of 6
/// ends on the narrow face's far edge, where rolling past makes another body, and a round of 4
/// fits both faces.
#[test]
fn only_a_round_that_ends_on_a_far_edge_stays_counted_in_turns() {
    crate::session::set_fixes(crate::test_corpus::solidcraft_fixes::solidcraft_fix_names())
        .unwrap();
    let bar = || crate::make_box([0.0; 3], [80.0, 10.0, 5.0]).unwrap();
    let round = |r: f64, edge_overflow| {
        let b = bar();
        let at = crate::pick::edges(&b, &[[40.0, 0.0, 5.0]], 1e-6)
            .unwrap()
            .unwrap();
        let options = BlendOptions {
            edge_overflow,
            ..BlendOptions::default()
        };
        let before = edges_kept();
        counting_kept_steps(|| {
            blend_with(&b, Blend::Round, &at, &[r], &[], Corners::Filled, options)
        })
        .unwrap();
        (edges_kept() - before, b.volume(1e-10).unwrap())
    };
    for (r, counted) in [(4.0, 0), (6.0, 1)] {
        let (count, kept) = round(r, EdgeOverflow::KeepEdges);
        let (_, rolled) = round(r, EdgeOverflow::RollPast);
        assert_eq!(count, counted, "{r}");
        assert_eq!(
            (kept - rolled).abs() > 1e-6,
            counted == 1,
            "{r}: {kept} {rolled}"
        );
    }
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
