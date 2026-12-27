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

/// The edges of `body` at the height `high` whose points there have a y over `over`.
#[allow(clippy::disallowed_methods)] // finds the picks, not ops geometry
fn edges_at(body: &Body, high: f64, over: f64) -> Vec<usize> {
    measure_body("edges_at", body, |k, b| {
        let mut picks = Vec::new();
        for (i, e) in b.edge_list().to_vec().into_iter().enumerate() {
            let along = edge::interval(b, e)?;
            let Some(curve) = edge::curve(b, e)? else {
                continue;
            };
            let mut level = true;
            for s in [0.25, 0.5, 0.75] {
                let at = curve.evaluate_point(k, along.evaluate(s))?;
                level &= (at.z - high).abs() < 1e-6 && at.y > over;
            }
            if level {
                picks.push(i);
            }
        }
        Ok(picks)
    })
    .unwrap()
}

/// tangency-labs/solidcraft#41317: a post on a disc that touches its edge, the disc's edge and the
/// post's foot rounded together. With the post a millionth of a millimetre past the edge, as drawn
/// in the app, the foot's round fails after the rims are made. The two turns are built twice, the
/// second time split where the contact crosses the post's seam (and once more like that where a
/// seam can be turned away, solidcraft#41231), and not twice more each time without stops on
/// knot lines, which took a hundred times as long. A blend after it that builds does so at once: a
/// bar's, and the disc's with the post on its edge exactly.
///
/// The disc's volume by hand, from the ball's path round the post: 6851.9917 the
/// disc with its edge rounded (Pappus), 537.2293 the post over it, 11.5027 the foot's round, which
/// dies out where the post touches the edge.
#[test]
fn rims_whose_foot_fails_are_not_built_again_without_knot_stops() {
    crate::session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied())
        .unwrap();
    let on = |base: Body, post: Body| {
        crate::boolean::boolean(base, post, crate::BooleanOp::Union)
            .unwrap()
            .unwrap()
    };
    let turns = |run: &dyn Fn()| {
        let before = RIMS_TURNS.with(std::cell::Cell::get);
        run();
        RIMS_TURNS.with(std::cell::Cell::get) - before
    };
    let disc_with_post_at = |y: f64| {
        on(
            crate::make_cylinder([0.0; 3], 13.427, 12.168).unwrap(),
            crate::make_cylinder([0.0, y, 11.168], 5.094, 7.566).unwrap(),
        )
    };
    let disc = disc_with_post_at(8.333_001);
    let picks = edges_at(&disc, 12.168, -20.0);
    let round = |b: &Body, picks: &[usize], r: f64| {
        blend(b, Blend::Round, picks, &[r], &[], Corners::Filled).map(|_| ())
    };
    let kept = edges_kept();
    // a refused blend is tried once more where the body has a seam to turn away from its ends
    let turned = measure_body("seams_to_turn", &disc, |k, b| {
        let chain: Vec<_> = picks
            .iter()
            .filter_map(|&i| b.edge_list().get(i).copied())
            .collect();
        Ok(!seam_turns_off_chain_ends(k, b, &chain)?.is_empty())
    })
    .unwrap();
    let most = if turned { 4 } else { 2 };
    let refused = std::cell::RefCell::new(Vec::new());
    for _ in 0..2 {
        let built = turns(&|| refused.borrow_mut().push(round(&disc, &picks, 1.5)));
        assert!((2..=most).contains(&built), "{built} {most} {refused:?}");
    }
    let refused = refused.into_inner();
    assert!(refused[0].is_err(), "it builds now: take another part");
    assert_eq!(refused[0], refused[1]);
    // a turn refused keeping an edge has been tried rolling past it: a caller has nothing to ask
    // again
    assert_eq!(edges_kept(), kept);
    let bar = on(
        crate::make_box([-25.0, -10.0, 0.0], [50.0, 20.0, 10.0]).unwrap(),
        crate::make_cylinder([5.0, 5.0, 0.0], 5.0, 20.0).unwrap(),
    );
    let picks = edges_at(&bar, 10.0, -1e-6);
    // the last try for square walls answers convex edges only: the foot makes it one it does not.
    // Asking does not count as an edit of the body
    let seen = bar.copy_counted().unwrap().1;
    assert!(any_concave(&bar, None, &picks));
    assert!(!any_concave(&bar, None, &edges_at(&bar, 0.0, -20.0)));
    assert_eq!(bar.copy_counted().unwrap().1, seen);
    assert_eq!(turns(&|| round(&bar, &picks, 1.0).unwrap()), 1);
    let disc = disc_with_post_at(8.333);
    let picks = edges_at(&disc, 12.168, -20.0);
    assert_eq!(turns(&|| round(&disc, &picks, 1.5).unwrap()), 1);
    let volume = disc.volume(1e-9).unwrap();
    assert!((volume - 7400.7237).abs() < 5e-3, "{volume}");
}

/// tangency-labs/solidcraft#41317: a turn refused keeping an edge is refused, and never built rolling
/// past the edge it was asked to keep. Where rolling past builds, the edge stays counted as kept: a
/// caller may ask for that. Refused both ways, nothing is left for a caller to try again.
#[test]
fn a_turn_refused_keeping_an_edge_leaves_rolling_past_to_the_caller() {
    let options = BlendOptions::default();
    assert_eq!(options.edge_overflow, EdgeOverflow::KeepEdges);
    // a turn that keeps an edge where it is asked to, and what it says each way
    let tried = |keeping: Result<u8>, past: Result<u8>| {
        let asked = std::cell::RefCell::new(Vec::new());
        let before = edges_kept();
        let made = tried_both_ways(options, |o| {
            asked.borrow_mut().push(o.edge_overflow);
            if o.edge_overflow.keeps_edges() {
                EDGES_KEPT.with(|n| n.set(n.get().wrapping_add(1)));
                return keeping.clone();
            }
            past.clone()
        });
        (made, asked.into_inner(), edges_kept() != before)
    };
    let (keep, roll) = (EdgeOverflow::KeepEdges, EdgeOverflow::RollPast);
    let (first, second) = (Error::Empty, Error::Exception);
    assert_eq!(tried(Ok(1), Ok(2)), (Ok(1), vec![keep], true));
    assert_eq!(
        tried(Err(first.clone()), Ok(2)),
        (Err(first.clone()), vec![keep, roll], true)
    );
    assert_eq!(
        tried(Err(first.clone()), Err(second)),
        (Err(first.clone()), vec![keep, roll], false)
    );
    assert_eq!(
        tried(Err(first.clone()), Err(Error::Cancelled)),
        (Err(Error::Cancelled), vec![keep, roll], true)
    );
    assert_eq!(
        tried(Err(Error::Cancelled), Ok(2)),
        (Err(Error::Cancelled), vec![keep], true)
    );
    // a turn that kept no edge rolled past already
    let runs = std::cell::Cell::new(0);
    let made: Result<u8> = tried_both_ways(options, |_| {
        runs.set(runs.get() + 1);
        Err(first.clone())
    });
    assert_eq!((made, runs.get()), (Err(first), 1));
}

/// tangency-labs/solidcraft#41317: only a foot refused with its rims built is marked, for the tries
/// after it and in the failure code. A round of 100 on a bar's rim is refused before there is a
/// foot to round, and has neither mark.
#[test]
fn only_a_foot_refused_with_its_rims_built_is_marked() {
    crate::session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied())
        .unwrap();
    let refused = |base: Body, post: Body, picks: (f64, f64), r: f64| {
        let body = crate::boolean::boolean(base, post, crate::BooleanOp::Union)
            .unwrap()
            .unwrap();
        let picks = edges_at(&body, picks.0, picks.1);
        let each = vec![r; picks.len()];
        let asked = Asked {
            order: None,
            edges: &picks,
            each: &each,
            edge_turns: &[],
            split: SplitEnds::No,
        };
        let turns = RIMS_TURNS.with(std::cell::Cell::get);
        let made = rims_before_feet(&body, asked, BlendOptions::default());
        assert!(made.is_err(), "r {r}: {made:?}");
        // the two turns were planned and begun
        assert_eq!(RIMS_TURNS.with(std::cell::Cell::get), turns + 1);
        let code = crate::session::failed_so_far().0;
        (
            refused_at_foot(),
            code.is_some_and(|c| c.call == FOOT_AFTER_RIMS),
        )
    };
    // (first, while no other refusal has left its code)
    let bar = refused(
        crate::make_box([-25.0, -10.0, 0.0], [50.0, 20.0, 10.0]).unwrap(),
        crate::make_cylinder([5.0, 5.0, 0.0], 5.0, 20.0).unwrap(),
        (10.0, -1e-6),
        100.0,
    );
    assert_eq!(bar, (false, false), "the rims");
    let disc = refused(
        crate::make_cylinder([0.0; 3], 13.427, 12.168).unwrap(),
        crate::make_cylinder([0.0, 8.333_001, 11.168], 5.094, 7.566).unwrap(),
        (12.168, -20.0),
        1.5,
    );
    assert_eq!(disc, (true, true), "the foot");
}

/// Another call's edit of the body right after the picks' places were read, before the rims are
/// rounded on a copy: the places would name edges of the body as it was, so the blend is
/// refused for it. A bar's top rim and the foot of a post on it that touches that side.
#[test]
fn an_edit_after_the_places_were_read_refuses_rims_before_feet() {
    crate::session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied())
        .unwrap();
    let bar = crate::make_box([-25.0, -10.0, 0.0], [50.0, 20.0, 10.0]).unwrap();
    let post = crate::make_cylinder([5.0, 5.0, 0.0], 5.0, 20.0).unwrap();
    let body = crate::boolean::boolean(bar, post, crate::BooleanOp::Union)
        .unwrap()
        .unwrap();
    // the edges at the bar's top on the post's half: the long rim and the post's foot
    let picks = edges_at(&body, 10.0, -1e-6);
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
