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

/// #26813's touching round is cut ahead of the chain ([`touching_faces_first`]). A cut that
/// fails answers with its own error, its class and the site it names kept (here a result the
/// proved boolean found no solid), not the corner's refusal; a cut that takes nothing is that
/// refusal, naming why and where; a cut that builds goes on with what it built.
#[test]
fn a_touching_round_s_failed_cut_keeps_its_own_error() {
    let at = Vec3::new(1.0, 2.0, 3.0);
    let failed = Error::NotSolidBecause(crate::SolidTest::NotManifold);
    assert_eq!(
        touching_cut_left(at, Err(failed.clone())).err(),
        Some(failed)
    );
    let refused = touching_cut_left(at, Ok(None)).err();
    let Some(Error::CornerUnsupported {
        why: Some(_),
        at: Some(p),
    }) = &refused
    else {
        panic!("{refused:?}");
    };
    assert_eq!(*p, [1.0, 2.0, 3.0]);
    let cut = crate::make_box([0.0; 3], [1.0; 3]).unwrap();
    let left = touching_cut_left(at, Ok(Some(cut))).unwrap();
    assert_eq!(left.counts().unwrap(), [6, 12, 8]);
}

/// #24060's slot with a post on its rounded end (the kernel case's operand `b8`, read as
/// tests/blend.rs reads it), whose chamfers [`turned_over_in_turns`] and
/// [`sides_turned_over_in_turns`] build in two turns.
fn slot_and_post() -> Body {
    use std::io::Read as _;
    let case = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../solidcore/tests/kernel_cases/fillets/",
        "24060-chamfer-slot-rim-running-into-post-foot.bodies.json.gz"
    );
    let mut text = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(case).unwrap())
        .read_to_string(&mut text)
        .unwrap();
    let records: serde_json::Value = serde_json::from_str(&text).unwrap();
    let record = serde_json::from_value(records["b8"].clone()).unwrap();
    Body::from_record(&record, true).unwrap().0
}

/// The slot's four top edges ([`slot_and_post`]), the slot moved `dx` in x, by place in its
/// native edge list: the rims y = 10 and y = -10, the left arc and the post's foot.
fn slot_edges(b: &Body, dx: f64) -> Vec<usize> {
    let at = [
        [0.0, 10.0, 10.0],
        [-35.0, 0.0, 10.0],
        [0.0, -10.0, 10.0],
        [15.0, 0.0, 10.0],
    ]
    .map(|[x, y, z]| [x + dx, y, z]);
    crate::pick::edges(b, &at, 1e-3).unwrap().unwrap()
}

/// 100 mm in x, and back.
const SHIFT: [[f64; 4]; 4] = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [100.0, 0.0, 0.0, 1.0],
];
const BACK: [[f64; 4]; 4] = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [-100.0, 0.0, 0.0, 1.0],
];

/// Another call's edit ([`TURNS_EDIT`]): the body moved 100 mm in x.
fn moved(b: &Body) {
    b.transform(&SHIFT).unwrap();
}

/// Both chamfer APIs' turns on the slot (`blend`'s [`turned_over_in_turns`],
/// `chamfer_sides_facing`'s [`sides_turned_over_in_turns`]), the slot moved by another call at
/// `at`: [`Error::ChangedMeanwhile`], the slot as the move left it, and the chamfer asked
/// afresh of the moved slot's edges built in full (the case's 11 faces and its volume,
/// measured moved back).
fn slot_chamfers_keep_a_move_at(at: TurnsEditAt) {
    const V: f64 = 16_230.653_924_441;
    type Chamfer = fn(&Body, &[usize]) -> Result<()>;
    crate::session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied())
        .unwrap();
    let by_size: Chamfer =
        |b, e| blend(b, Blend::Chamfer, e, &[1.0], &[], Corners::Filled).map(|_| ());
    let by_sides: Chamfer =
        |b, e| chamfer_sides_facing(b, e, 1.0, ChamferSecond::Distance(1.0), [0.0, 0.0, 1.0]);
    for (name, chamfer) in [("blend", by_size), ("chamfer_sides_facing", by_sides)] {
        let slot = slot_and_post();
        let counts = slot.counts().unwrap();
        TURNS_EDIT.with(|e| e.set(Some((at, moved))));
        let got = chamfer(&slot, &slot_edges(&slot, 0.0));
        let unmade = TURNS_EDIT.with(std::cell::Cell::take);
        assert!(
            unmade.is_none(),
            "{name} {at:?}: no turns reached the edit: {got:?}"
        );
        assert_eq!(got, Err(Error::ChangedMeanwhile), "{name} {at:?}");
        // the slot as the move left it
        assert_eq!(slot.counts().unwrap(), counts, "{name} {at:?}");
        let class = |p| slot.classify_point(p).unwrap();
        assert_eq!(class([70.0, 0.0, 5.0]), crate::PointClass::Inside, "{name}");
        assert_eq!(
            class([-30.0, 0.0, 5.0]),
            crate::PointClass::Outside,
            "{name}"
        );
        // chosen afresh on the moved slot, the chamfer is built in full
        chamfer(&slot, &slot_edges(&slot, 100.0)).unwrap();
        assert_eq!(slot.counts().unwrap(), [11, 25, 16], "{name} {at:?}");
        slot.transform(&BACK).unwrap();
        let v = slot.volume(1e-8).unwrap();
        assert!((v - V).abs() < 1e-9 * V, "{name} {at:?}: {v}");
    }
}

/// The install guards of the turned chamfers (`turned_over_in_turns`'s and
/// `sides_turned_over_in_turns`'s): an edit made once the turns are built on the copy, before
/// the result is installed, keeps the result out.
#[test]
fn turned_chamfers_keep_a_move_made_before_their_install() {
    slot_chamfers_keep_a_move_at(TurnsEditAt::AfterTurns);
}

/// The turned chamfers' selection ([`Turned::selected`]): an edit made after the edges' places
/// (and the first faces) were read off the slot, before the turns' copy is taken, keeps the
/// result out, though the copy and its install see one body: the places name the edges only
/// on the body they were read off.
#[test]
fn turned_chamfers_keep_a_move_made_after_their_edges_were_read() {
    slot_chamfers_keep_a_move_at(TurnsEditAt::BeforeCopy);
}

/// #23551's full round of the 40 x 30 x 6 plate (`full_round_in_turns`), the plate moved after
/// its edges' places were read, before the turns' copy: [`Error::ChangedMeanwhile`], the plate
/// as the move left it, and the full round asked afresh built (4896 + 558 pi, moved back).
#[test]
fn a_full_round_keeps_a_move_made_after_its_edges_were_read() {
    crate::session::set_thread_fixes(crate::test_corpus::solidcraft_fixes::solidcraft_fix_names())
        .unwrap();
    let plate = crate::make_box([0.0; 3], [40.0, 30.0, 6.0]).unwrap();
    let all: Vec<usize> = (0..12).collect();
    TURNS_EDIT.with(|e| e.set(Some((TurnsEditAt::BeforeCopy, moved))));
    let got = blend(&plate, Blend::Round, &all, &[3.0], &[], Corners::Filled);
    let unmade = TURNS_EDIT.with(std::cell::Cell::take);
    assert!(unmade.is_none(), "no turns reached the edit: {got:?}");
    assert!(matches!(got, Err(Error::ChangedMeanwhile)), "{got:?}");
    assert_eq!(plate.counts().unwrap(), [6, 12, 8]);
    let class = |p| plate.classify_point(p).unwrap();
    assert_eq!(class([120.0, 15.0, 3.0]), crate::PointClass::Inside);
    assert_eq!(class([20.0, 15.0, 3.0]), crate::PointClass::Outside);
    blend(&plate, Blend::Round, &all, &[3.0], &[], Corners::Filled).unwrap();
    assert_eq!(plate.counts().unwrap(), [18, 32, 16]);
    plate.transform(&BACK).unwrap();
    let want = 4896.0 + 558.0 * std::f64::consts::PI;
    let v = plate.volume(1e-8).unwrap();
    assert!((v - want).abs() < 1e-9 * want, "{v} vs {want}");
}

/// A pick's ray past the plate of [`full_round_with`]: it meets none of the plate's faces'
/// boxes, so its solve builds no face cache.
const PAST_THE_PLATE: ([f64; 3], [f64; 3]) = ([100.0, 15.0, 3.0], [1.0, 0.0, 0.0]);

/// A pick's ray up through the plate's floor, away from its edges.
const UP_THROUGH_THE_FLOOR: ([f64; 3], [f64; 3]) = ([20.0, 15.0, -10.0], [0.0, 0.0, 1.0]);

/// What a ray fired at a body did: its answer, whether it wrote to the B-rep ([`Body::stamp`]
/// moved) and whether it counted as a change of the body (what the install of a result built
/// on a copy checks, [`Body::take_from_unchanged`]).
type Fired = (Result<Option<crate::RayHit>>, bool, bool);

/// `ray` fired at `b`, as [`Fired`] notes it.
fn fired(b: &Body, (origin, direction): ([f64; 3], [f64; 3])) -> Fired {
    let (stamp, edits) = (b.stamp(), b.edits_now());
    let hit = b.fire_ray(&b.own_order(), origin, direction);
    (hit, b.stamp() != stamp, b.edits_now() != edits)
}

thread_local! {
    /// The rays the reads below fired at [`TURNS_EDIT`], as [`fired`] notes them.
    static FIRED: std::cell::RefCell<Vec<Fired>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Another call's reads ([`TURNS_EDIT`]): [`PAST_THE_PLATE`] fired twice, the first making
/// again the search structure the blend's own reads of the plate dropped, the second over the
/// one the first kept.
fn rays_past(b: &Body) {
    for _ in 0..2 {
        let one = fired(b, PAST_THE_PLATE);
        FIRED.with(|f| f.borrow_mut().push(one));
    }
}

/// [`rays_past`], then another call's edit: the plate moved ([`moved`]).
fn rays_past_then_moved(b: &Body) {
    rays_past(b);
    moved(b);
}

thread_local! {
    /// What [`a_trim_made_through_the_ray_guard`] did at [`TURNS_EDIT`]: its answer (whether
    /// the use it left without a trim has one again), whether it moved the plate's stamp
    /// ([`Body::stamp`]) and how many changes of the plate it counted.
    static MADE: std::cell::Cell<Option<(Result<bool>, bool, u64)>> =
        const { std::cell::Cell::new(None) };
}

/// Another call's ray fire that writes ([`TURNS_EDIT`]), made deterministic: through the
/// plate's ray guard (`with_body_rays`, which `fire_ray` fires through), the plate's first edge
/// use left without its UV trim and the trim made again (`BrepEdit::edit`, then
/// `create_missing_uv_trim_curves`), the lazy edit a ray's solve makes for a face that lacks a
/// trim. A use's trim is the one its mated pair keeps, on the pair's `Same` member, which the
/// first use need not be: it is dropped and read as the kernel does (`delete_uv_trim_curve`,
/// `uv_trim_curve`), never off the use's own slot, which stays empty on the other member. A ray
/// up through the floor at this point writes nothing, so it cannot serve.
fn a_trim_made_through_the_ray_guard(b: &Body) {
    use solidcore::topology::edgeuse::p1::{delete_uv_trim_curve, uv_trim_curve};
    let (stamp, edits) = (b.stamp(), b.edits_now());
    let made = crate::session::with_body_rays("a trim made", b, |k, mut br, _| {
        let eu = br.edgeuses().ids().next().unwrap();
        let brep = br.edit()?;
        delete_uv_trim_curve(brep, eu)?;
        let lacked = uv_trim_curve(brep, eu)?.0.is_none();
        solidcore::topology::brep::p2::create_missing_uv_trim_curves(k, brep)?;
        Ok(lacked && uv_trim_curve(brep, eu)?.0.is_some())
    });
    let one = (made, b.stamp() != stamp, b.edits_now().wrapping_sub(edits));
    MADE.with(|m| m.set(Some(one)));
}

/// #23551's full round of a fresh 40 x 30 x 6 plate (`full_round_in_turns`), `edit` made once
/// the turns are built on their copy, before their install: the plate, the blend's answer and
/// the rays `edit` fired.
fn full_round_with(edit: fn(&Body)) -> (Body, Result<()>, Vec<Fired>) {
    let plate = crate::make_box([0.0; 3], [40.0, 30.0, 6.0]).unwrap();
    let all: Vec<usize> = (0..12).collect();
    FIRED.with(|f| f.borrow_mut().clear());
    TURNS_EDIT.with(|e| e.set(Some((TurnsEditAt::AfterTurns, edit))));
    let got = blend(&plate, Blend::Round, &all, &[3.0], &[], Corners::Filled);
    let unmade = TURNS_EDIT.with(std::cell::Cell::take);
    assert!(unmade.is_none(), "no turns reached the edit: {got:?}");
    let meanwhile = FIRED.with(std::cell::RefCell::take);
    (plate, got.map(|_| ()), meanwhile)
}

/// A pick's rays at the plate while its full round is built on a copy: past the plate (so
/// they build no face cache), the first since the blend's own reads dropped the plate's search
/// structure, the second over the one the first kept. They write nothing and are no change of
/// the plate, so the round is installed, where each counted as an edit and the blend answered
/// [`Error::ChangedMeanwhile`]; the rounded plate answers a ray after them. Control: the same
/// rays and then a move keep the round out, the plate as the move left it.
#[test]
fn a_full_round_is_installed_past_rays_that_write_nothing_while_it_is_built() {
    crate::session::set_thread_fixes(crate::test_corpus::solidcraft_fixes::solidcraft_fix_names())
        .unwrap();
    let quiet: [Fired; 2] = [(Ok(None), false, false), (Ok(None), false, false)];
    let (plate, got, meanwhile) = full_round_with(rays_past);
    assert_eq!(meanwhile, quiet, "the rays past the plate");
    assert_eq!(got, Ok(()));
    assert_eq!(plate.counts().unwrap(), [18, 32, 16]);
    let want = 4896.0 + 558.0 * std::f64::consts::PI;
    let v = plate.volume(1e-8).unwrap();
    assert!((v - want).abs() < 1e-9 * want, "{v} vs {want}");
    let (floor, ..) = fired(&plate, UP_THROUGH_THE_FLOOR);
    let at = floor.unwrap().map(|h| h.distance);
    assert!(at.is_some_and(|d| (d - 10.0).abs() < 1e-6), "{at:?}");

    // control: the same rays, then a move
    let (plate, got, meanwhile) = full_round_with(rays_past_then_moved);
    assert_eq!(meanwhile, quiet, "then the move");
    assert_eq!(got, Err(Error::ChangedMeanwhile));
    assert_eq!(plate.counts().unwrap(), [6, 12, 8]);
    let class = |p| plate.classify_point(p).unwrap();
    assert_eq!(class([120.0, 15.0, 3.0]), crate::PointClass::Inside);
    assert_eq!(class([20.0, 15.0, 3.0]), crate::PointClass::Outside);
}

/// A ray fire that writes to the plate while its full round is built on a copy
/// ([`a_trim_made_through_the_ray_guard`]): the trim made again, the plate's stamp moved and
/// one change counted. It keeps the round out ([`Error::ChangedMeanwhile`]), the plate as the
/// write left it; the round asked again, with nothing in between, is installed.
#[test]
fn a_full_round_keeps_out_a_ray_that_wrote_while_it_was_built() {
    crate::session::set_thread_fixes(crate::test_corpus::solidcraft_fixes::solidcraft_fix_names())
        .unwrap();
    MADE.with(|m| m.set(None));
    let (plate, got, _) = full_round_with(a_trim_made_through_the_ray_guard);
    let made = MADE.with(std::cell::Cell::take);
    assert_eq!(made, Some((Ok(true), true, 1)), "the guarded write");
    assert_eq!(got, Err(Error::ChangedMeanwhile));
    assert_eq!(plate.counts().unwrap(), [6, 12, 8]);
    let all: Vec<usize> = (0..12).collect();
    blend(&plate, Blend::Round, &all, &[3.0], &[], Corners::Filled).unwrap();
    assert_eq!(plate.counts().unwrap(), [18, 32, 16]);
    let want = 4896.0 + 558.0 * std::f64::consts::PI;
    let v = plate.volume(1e-8).unwrap();
    assert!((v - want).abs() < 1e-9 * want, "{v} vs {want}");
}

thread_local! {
    /// What [`exported`] did at [`TURNS_EDIT`]: whether the export succeeded, whether it moved
    /// the plate's stamp ([`Body::stamp`]) and whether it counted as a change of the plate.
    static EXPORTED: std::cell::Cell<Option<(bool, bool, bool)>> =
        const { std::cell::Cell::new(None) };
}

/// Another call's record export of the plate ([`TURNS_EDIT`]), read only: the plate has every
/// trim, so [`Body::to_record`] makes none.
fn exported(b: &Body) {
    let (stamp, edits) = (b.stamp(), b.edits_now());
    let ok = b.to_record().is_ok();
    let one = (ok, b.stamp() != stamp, b.edits_now() != edits);
    EXPORTED.with(|e| e.set(Some(one)));
}

/// [`exported`], then another call's edit through the export's guard: the plate's top raised
/// 1 ([`crate::offset_faces`]).
fn exported_then_top_raised(b: &Body) {
    exported(b);
    let picked = crate::pick::faces(b, &[[20.0, 15.0, 6.0]], 1e-3).unwrap();
    let (top, order) = (picked.unwrap()[0], b.own_order());
    crate::offset_faces(b, &order, &[top], 1.0).unwrap();
}

/// A record export of the plate while its full round is built on a copy ([`exported`]): it
/// succeeds, writes nothing and is no change of the plate, so the round is installed, where
/// the export counted as an edit and the blend answered [`Error::ChangedMeanwhile`]. Control:
/// the same export, then a face offset through the same guard, keep the round out, the plate
/// as the offset left it (40 x 30 x 7).
#[test]
fn a_full_round_is_installed_past_a_record_export_that_writes_nothing() {
    crate::session::set_thread_fixes(crate::test_corpus::solidcraft_fixes::solidcraft_fix_names())
        .unwrap();
    let quiet = Some((true, false, false));
    EXPORTED.with(|e| e.set(None));
    let (plate, got, _) = full_round_with(exported);
    let made = EXPORTED.with(std::cell::Cell::take);
    assert_eq!(made, quiet, "the export");
    assert_eq!(got, Ok(()));
    assert_eq!(plate.counts().unwrap(), [18, 32, 16]);
    let want = 4896.0 + 558.0 * std::f64::consts::PI;
    let v = plate.volume(1e-8).unwrap();
    assert!((v - want).abs() < 1e-9 * want, "{v} vs {want}");

    // control: the same export, then the top raised
    let (plate, got, _) = full_round_with(exported_then_top_raised);
    let made = EXPORTED.with(std::cell::Cell::take);
    assert_eq!(made, quiet, "then the offset");
    assert_eq!(got, Err(Error::ChangedMeanwhile));
    assert_eq!(plate.counts().unwrap(), [6, 12, 8]);
    let v = plate.volume(1e-8).unwrap();
    assert!((v - 8400.0).abs() < 1e-6, "{v}");
}

/// Other calls' sessions on `b` ([`TURNS_EDIT`]) that leave it as it was: a kept one that wrote
/// nothing, then a move refused under [`with_body`] and one refused under the ray guard
/// ([`crate::session::with_body_rays`]), each put back as another B-rep value.
fn left_as_it_was(b: &Body) {
    use solidcore::topology::brep::mirror::transform_matrix;
    let kept: Result<()> = with_body("kept, wrote nothing", b, |_, _| Ok(()));
    let refused: Result<()> = with_body("moved, then refused", b, |k, br| {
        transform_matrix(k, br, &SHIFT, true)?;
        Err(SolidError::invalid_input("test", "refused"))
    });
    let ray: Result<()> = crate::session::with_body_rays("refused", b, |k, mut br, _| {
        transform_matrix(k, br.edit()?, &SHIFT, true)?;
        Err(SolidError::invalid_input("test", "refused"))
    });
    assert!(kept.is_ok() && refused.is_err() && ray.is_err());
}

/// [`left_as_it_was`], then another call's kept move ([`moved`]).
fn left_then_moved(b: &Body) {
    left_as_it_was(b);
    moved(b);
}

/// #23551's full round of a 40 x 30 x 6 plate (`full_round_in_turns`) is built and installed
/// past other calls' sessions that leave the plate as it was ([`left_as_it_was`]), made after
/// its edges were read (before the turns' copy) or once its turns are built (before their
/// install): 18 faces, 4896 + 558 pi, where the plate was. Control: the same sessions and then
/// a kept move keep the round out ([`Error::ChangedMeanwhile`]), the plate as the move left it.
#[test]
fn a_full_round_stands_past_sessions_put_back_or_kept_untouched() {
    crate::session::set_thread_fixes(crate::test_corpus::solidcraft_fixes::solidcraft_fix_names())
        .unwrap();
    let all: Vec<usize> = (0..12).collect();
    let round = |at: TurnsEditAt, edit: fn(&Body)| {
        let plate = crate::make_box([0.0; 3], [40.0, 30.0, 6.0]).unwrap();
        TURNS_EDIT.with(|e| e.set(Some((at, edit))));
        let got = blend(&plate, Blend::Round, &all, &[3.0], &[], Corners::Filled).map(|_| ());
        let unmade = TURNS_EDIT.with(std::cell::Cell::take);
        assert!(
            unmade.is_none(),
            "{at:?}: no turns reached the edit: {got:?}"
        );
        (plate, got)
    };
    let want = 4896.0 + 558.0 * std::f64::consts::PI;
    for at in [
        TurnsEditAt::BeforeCopy,
        TurnsEditAt::AfterTurns,
        TurnsEditAt::BeforePlan,
    ] {
        let (plate, got) = round(at, left_as_it_was);
        assert_eq!(got, Ok(()), "{at:?}");
        assert_eq!(plate.counts().unwrap(), [18, 32, 16], "{at:?}");
        let v = plate.volume(1e-8).unwrap();
        assert!((v - want).abs() < 1e-9 * want, "{at:?}: {v} vs {want}");
        let inside = plate.classify_point([20.0, 15.0, 3.0]).unwrap();
        assert_eq!(inside, crate::PointClass::Inside, "{at:?}");

        let (plate, got) = round(at, left_then_moved);
        assert_eq!(got, Err(Error::ChangedMeanwhile), "{at:?}: the move");
        assert_eq!(
            crate::session::failed_so_far(),
            (Some(Error::ChangedMeanwhile.failure_code("blend")), None),
            "{at:?}"
        );
        assert_eq!(plate.counts().unwrap(), [6, 12, 8], "{at:?}");
        let moved_to = plate.classify_point([120.0, 15.0, 3.0]).unwrap();
        assert_eq!(moved_to, crate::PointClass::Inside, "{at:?}");
    }
}

/// #24691's turned chamfers by sides of #24060's slot (`chamfer_sides_facing`'s
/// [`sides_turned_over_in_turns`], whose first faces are read through [`read_selection`]) are
/// built in full past other calls' sessions that leave the slot as it was ([`left_as_it_was`]),
/// made before the turns' copy or before their install: the case's 11 faces and its volume,
/// where the slot was.
#[test]
fn turned_chamfers_by_sides_stand_past_sessions_put_back_or_kept_untouched() {
    const V: f64 = 16_230.653_924_441;
    crate::session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied())
        .unwrap();
    for at in [TurnsEditAt::BeforeCopy, TurnsEditAt::AfterTurns] {
        let slot = slot_and_post();
        let edges = slot_edges(&slot, 0.0);
        TURNS_EDIT.with(|e| e.set(Some((at, left_as_it_was))));
        let second = ChamferSecond::Distance(1.0);
        let got = chamfer_sides_facing(&slot, &edges, 1.0, second, [0.0, 0.0, 1.0]);
        let unmade = TURNS_EDIT.with(std::cell::Cell::take);
        assert!(
            unmade.is_none(),
            "{at:?}: no turns reached the edit: {got:?}"
        );
        assert_eq!(got, Ok(()), "{at:?}");
        assert_eq!(slot.counts().unwrap(), [11, 25, 16], "{at:?}");
        let v = slot.volume(1e-8).unwrap();
        assert!((v - V).abs() < 1e-9 * V, "{at:?}: {v}");
        let inside = slot.classify_point([-30.0, 0.0, 5.0]).unwrap();
        assert_eq!(inside, crate::PointClass::Inside, "{at:?}");
    }
}

/// A read of the selection ([`read_selection`]) is made past sessions that leave the body as
/// it was ([`left_as_it_was`]) and moves the selection on with a write of its own (as a
/// chamfer's chain or first-face measures may build trims); after another call's kept move it
/// is not made ([`Error::ChangedMeanwhile`]), the selection where it was.
#[test]
fn a_selection_read_follows_its_own_write_and_refuses_another_call_s() {
    let plate = crate::make_box([0.0; 3], [40.0, 30.0, 6.0]).unwrap();
    let mut at = plate.content();
    left_as_it_was(&plate);
    let read = read_selection("a read", &plate, &mut at, |_, b| Ok(b.edge_list().len()));
    assert_eq!(read, Ok(12));
    assert!(
        at == plate.content(),
        "a read that wrote nothing moved the selection"
    );
    let was = at.clone();
    let wrote = read_selection("a read that writes", &plate, &mut at, |_, b| {
        let tolerance = b.tolerance();
        b.set_tolerance(tolerance);
        Ok(())
    });
    assert_eq!(wrote, Ok(()));
    assert!(at != was, "the read's write left the selection behind");
    assert!(
        at == plate.content(),
        "the selection is not the body the read left"
    );
    moved(&plate);
    let before = at.clone();
    let mut ran = false;
    let stale = read_selection("a stale read", &plate, &mut at, |_, _| {
        ran = true;
        Ok(())
    });
    assert_eq!(stale, Err(Error::ChangedMeanwhile));
    assert!(!ran, "the read was made of the moved plate");
    assert!(
        at == before,
        "the selection moved with the other call's write"
    );
}

#[test]
fn a_rejected_selection_leaves_the_newer_body_available_for_install() {
    let plate = crate::make_box([0.0; 3], [40.0, 30.0, 6.0]).unwrap();
    let mut at = plate.content();
    moved(&plate);
    let (built, seen) = plate.copy_counted().unwrap();
    let got = read_selection("stale", &plate, &mut at, |_, _| Ok(()));
    assert_eq!(got, Err(Error::ChangedMeanwhile));
    assert_eq!(plate.edits_now(), seen);
    assert!(plate.take_from_unchanged(&built, seen).is_ok());
}

#[test]
fn a_refusal_from_a_copy_requires_the_same_selection() {
    let wall = crate::make_box([0.; 3], [40., 30., 6.]).unwrap();
    let fuel = Error::OutOfFuel {
        op: "blend",
        spent: 1,
        limit: 1,
    };
    for (cause, expected) in [
        (Error::NoRoom, Error::ChangedMeanwhile),
        (Error::Cancelled, Error::Cancelled),
        (fuel.clone(), fuel),
    ] {
        let mut selected = wall.content();
        let got: Result<()> = held_or_one_offset(&wall, &mut selected, |_| {
            moved(&wall);
            Err(cause.clone())
        });
        assert_eq!(got, Err(expected));
    }
}

#[test]
fn an_offset_retry_follows_only_its_own_selection_read() {
    for concurrent in [false, true] {
        let plate = crate::make_box([0.; 3], [40., 30., 6.]).unwrap();
        let mut selected = plate.content();
        // A first-face measure may build a trim before the chamfer declines.
        read_selection("initial measure", &plate, &mut selected, |_, b| {
            b.set_tolerance(b.tolerance());
            Ok(())
        })
        .unwrap();
        if concurrent {
            moved(&plate);
        }
        let result = retry_offset(&plate, &mut selected, |selection| {
            read_selection("retry", &plate, selection, |_, _| Ok(()))
        });
        assert_eq!(
            result,
            if concurrent {
                Err(Error::ChangedMeanwhile)
            } else {
                Ok(())
            }
        );
    }
}

#[test]
fn an_ordered_copy_checks_the_selection_before_mapping_the_faces() {
    let plate = crate::make_box([0.0; 3], [40.0, 30.0, 6.0]).unwrap();
    let selected = plate.content();
    let order = plate.own_order();
    assert!(copy_for_picks(&plate, &selected, Some(&order)).is_ok());
    *plate.lock() = Brep::new();
    for picks in [Some(&order), None] {
        assert!(matches!(
            apex_cone::chamfer_to_apex(
                &plate,
                &selected,
                picks,
                &[0],
                apex_cone::Sizes::Equal(1.),
                Contract::Closed
            ),
            Err(Error::ChangedMeanwhile)
        ));
        assert!(matches!(
            copy_for_picks(&plate, &selected, picks),
            Err(Error::ChangedMeanwhile)
        ));
    }
    assert!(matches!(
        copy_for_picks(&plate, &plate.content(), Some(&order)),
        Err(Error::Record(_))
    ));
}

#[test]
fn a_selection_cannot_return_with_a_swapped_back_brep() {
    let plate = crate::make_box([0.0; 3], [40.0, 30.0, 6.0]).unwrap();
    let other = crate::make_box([0.0; 3], [4.0, 3.0, 1.0]).unwrap();
    let mut at = plate.content();
    let swap = || std::mem::swap(&mut *plate.lock(), &mut *other.lock());
    swap();
    let wrong = plate.copy().unwrap();
    swap();
    assert_eq!(
        plate.take_from_same(&wrong, &at),
        Err(Error::ChangedMeanwhile)
    );
    let got = read_selection("swapped back", &plate, &mut at, |_, _| Ok(()));
    assert_eq!(got, Err(Error::ChangedMeanwhile));
    assert!((plate.volume(1e-8).unwrap() - 7200.0).abs() < 1e-8);
}

/// Keep the hook local to this test's thread and check the last report
/// even if a private call also failed while building an alternative.
fn check_stale_report<T>(call: &'static str, edit: impl FnOnce() -> Result<T>) -> Result<T> {
    use std::sync::{Arc, Mutex};
    let _turn = crate::session::tests::HOOKED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let reports = Arc::new(Mutex::new(Vec::new()));
    let seen = reports.clone();
    let thread = std::thread::current().id();
    let wanted = Error::ChangedMeanwhile.failure_code(call);
    crate::session::failure_back((Some(wanted), Some("previous".to_owned())));
    crate::session::set_failure_hook(Some(Arc::new(move |f| {
        if std::thread::current().id() == thread {
            let taken = crate::session::take_failure_code();
            let _ = crate::session::take_failure_detail();
            seen.lock().unwrap().push((
                f.code,
                taken == Some(f.code)
                    && !f.inputs.is_empty()
                    && f.inputs.iter().all(|(_, data)| data.is_err()),
            ));
        }
    })));
    let result = edit();
    crate::session::set_failure_hook(None);
    let reports = reports.lock().unwrap();
    assert_eq!(reports.last(), Some(&(wanted, true)), "{reports:?}");
    assert_eq!(
        reports.iter().filter(|(code, _)| *code == wanted).count(),
        1,
        "{reports:?}"
    );
    assert_eq!(crate::session::failed_so_far(), (Some(wanted), None));
    result
}

#[test]
fn a_refused_chamfer_does_not_retry_the_picks_on_a_moved_slot() {
    crate::session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied())
        .unwrap();
    for sides in [false, true] {
        for at in [
            None,
            Some(TurnsEditAt::Refused),
            Some(TurnsEditAt::AfterDecline),
        ] {
            let slot = slot_and_post();
            let edges = slot_edges(&slot, 0.);
            let counts = slot.counts().unwrap();
            if let Some(at) = at {
                TURNS_EDIT.with(|e| e.set(Some((at, moved))));
            }
            // The chamfer is larger than the slot, so a turn refuses on the copy.
            let ask = || {
                if sides {
                    chamfer_sides_facing(
                        &slot,
                        &edges,
                        100.0,
                        ChamferSecond::Distance(100.0),
                        [0.0, 0.0, 1.0],
                    )
                } else {
                    blend(
                        &slot,
                        Blend::Chamfer,
                        &edges,
                        &[100.0],
                        &[],
                        Corners::Filled,
                    )
                    .map(|_| ())
                }
            };
            let result = match at {
                Some(_) => check_stale_report(if sides { "chamfer_sides" } else { "blend" }, ask),
                None => ask(),
            };
            assert!(
                TURNS_EDIT.with(std::cell::Cell::take).is_none(),
                "{sides}: {result:?}"
            );
            if at.is_none() {
                assert!(
                    result.is_err() && result != Err(Error::ChangedMeanwhile),
                    "{sides} {result:?}"
                );
                assert_eq!(slot.counts().unwrap(), counts);
                continue;
            }
            assert_eq!(result, Err(Error::ChangedMeanwhile));
            assert_eq!(slot.counts().unwrap(), counts);
            assert_eq!(
                slot.classify_point([70.0, 0.0, 5.0]).unwrap(),
                crate::PointClass::Inside
            );
        }
    }
}

#[test]
fn the_first_refusal_does_not_authorize_a_round_on_a_new_plate() {
    crate::session::set_thread_fixes(crate::test_corpus::solidcraft_fixes::solidcraft_fix_names())
        .unwrap();
    let plate = crate::make_box([0.0; 3], [40.0, 30.0, 6.0]).unwrap();
    TURNS_EDIT.with(|e| e.set(Some((TurnsEditAt::BeforePlan, moved))));
    let got = blend(
        &plate,
        Blend::Round,
        &(0..12).collect::<Vec<_>>(),
        &[3.0],
        &[],
        Corners::Filled,
    )
    .map(|_| ());
    assert!(TURNS_EDIT.with(std::cell::Cell::take).is_none());
    assert_eq!(got, Err(Error::ChangedMeanwhile));
    assert_eq!(plate.counts().unwrap(), [6, 12, 8]);
}

#[test]
fn the_fit_belongs_to_the_plate_that_refused_the_round() {
    crate::session::set_thread_fixes(crate::test_corpus::solidcraft_fixes::solidcraft_fix_names())
        .unwrap();
    let all: Vec<_> = (0..12).collect();
    for step in [TurnsEditAt::BeforeFit, TurnsEditAt::AfterFit] {
        let plate = crate::make_box([0.; 3], [40., 30., 6.]).unwrap();
        let ask = || blend(&plate, Blend::Round, &all, &[3.01], &[], Corners::Filled);
        assert!(
            matches!(ask(),Err(Error::TooLarge{size,builds:true,..}) if (size-2.999).abs()<1e-9)
        );
        TURNS_EDIT.with(|e| e.set(Some((step, moved))));
        let got = check_stale_report("blend", ask);
        assert!(TURNS_EDIT.with(std::cell::Cell::take).is_none());
        assert!(matches!(got, Err(Error::ChangedMeanwhile)), "{got:?}");
    }
}

/// A diagnostic on the private copy can find a continuation, find none,
/// or fail. None of those answers describes a body that has moved.
#[test]
fn a_chain_diagnosis_is_current_only_while_the_picks_are() {
    for ordered in [false, true] {
        for answer in [
            Ok(Some((0usize, 1usize))),
            Ok(None),
            Err(SolidError::sm_err("chain_runs_on")),
        ] {
            let plate = crate::make_box([0.; 3], [40., 30., 6.]).unwrap();
            let selected = plate.content();
            let order = ordered.then(|| plate.own_order());
            let got = measure_picks(
                "chain_runs_on",
                &plate,
                &selected,
                order.as_ref(),
                |_, _, _| {
                    std::thread::scope(|s| s.spawn(|| moved(&plate)).join().unwrap());
                    answer
                },
            );
            assert_eq!(got, Err(Error::ChangedMeanwhile), "ordered {ordered}");
            assert_ne!(plate.content(), selected);
        }
    }
}

/// A concurrent move must not mask cancellation or exhausted fuel.
#[test]
fn a_chain_diagnosis_keeps_a_stop_during_the_measure() {
    let plate = crate::make_box([0.; 3], [40., 30., 6.]).unwrap();
    let token = crate::cancel::CancelToken::new();
    let shift = || std::thread::scope(|s| s.spawn(|| moved(&plate)).join().unwrap());
    let selected = plate.content();
    let cancelled = crate::cancel::within(&token, || {
        measure_picks("chain_runs_on", &plate, &selected, None, |_, _, _| {
            shift();
            token.cancel();
            Ok(())
        })
    });
    assert_eq!(cancelled, Err(Error::Cancelled));
    assert_ne!(plate.content(), selected);
    let selected = plate.content();
    let out = crate::fuel::within(crate::fuel::Fuel::Limit(10_000), || {
        measure_picks("chain_runs_on", &plate, &selected, None, |k, _, _| {
            shift();
            for _ in 0..=10_000 {
                k.check_cancelled("chain_runs_on")?;
            }
            Ok(())
        })
    });
    assert_ne!(plate.content(), selected);
    assert!(
        matches!(
            out,
            Err(Error::OutOfFuel {
                op: "chain_runs_on",
                ..
            })
        ),
        "{out:?}"
    );
}

#[test]
fn a_cancelled_band_search_stops_before_reading_a_plain_face() {
    let plate = crate::make_box([0.; 3], [40., 30., 6.]).unwrap();
    let selected = plate.content();
    let order = plate.own_order();
    let token = crate::cancel::CancelToken::new();
    token.cancel();
    crate::cancel::within(&token, || {
        for picks in [None, Some(&order)] {
            let got = band_features::round_over(
                &plate,
                &selected,
                picks,
                Blend::Round,
                &[0],
                &[1.],
                |_, _| panic!("a plain face has no islands"),
            );
            assert_eq!(got, Err(Error::Cancelled));
        }
    });
}

#[test]
fn the_rim_plan_requires_the_selected_plate() {
    let plate = crate::make_box([0.; 3], [40., 30., 6.]).unwrap();
    let selected = plate.content();
    let order = plate.own_order();
    *plate.lock() = Brep::new();
    for order in [None, Some(&order)] {
        let asked = Asked {
            order,
            edges: &[0],
            each: &[1.],
            edge_turns: &[],
            split: SplitEnds::No,
        };
        assert_eq!(
            chain_runs_on(&plate, &selected, order, &[0]),
            Err(Error::ChangedMeanwhile)
        );
        let got = curved_rim_in_passes(&plate, &selected, asked, BlendOptions::default());
        assert!(matches!(got, Err(Error::ChangedMeanwhile)), "{got:?}");
        let got = consume::blend_consuming_faces(
            &plate,
            &selected,
            order,
            Blend::Round,
            &[0, 1],
            &[1., 1.],
            BlendOptions::default(),
            SplitEnds::No,
        );
        assert_eq!(got, Err(Error::ChangedMeanwhile));
    }
}

#[test]
fn cancellation_after_turns_keeps_the_original_body() {
    crate::session::set_thread_fixes(crate::test_corpus::solidcraft_fixes::solidcraft_fix_names())
        .unwrap();
    let plate = crate::make_box([0.; 3], [40., 30., 6.]).unwrap();
    let selected = plate.content();
    let all: Vec<_> = (0..12).collect();
    for (step, radius) in [(TurnsEditAt::AfterTurns, 3.), (TurnsEditAt::AfterFit, 3.01)] {
        let token = crate::cancel::CancelToken::new();
        TURNS_EDIT.with(|e| {
            e.set(Some((step, |_| {
                crate::cancel::current().unwrap().cancel();
            })));
        });
        let prior = (Some(Error::ChangedMeanwhile.failure_code("before")), None);
        crate::session::failure_back(prior.clone());
        let got = crate::cancel::within(&token, || {
            blend(&plate, Blend::Round, &all, &[radius], &[], Corners::Filled)
        });
        assert!(TURNS_EDIT.with(std::cell::Cell::take).is_none());
        assert_eq!(plate.content(), selected);
        assert!(matches!(got, Err(Error::Cancelled)), "{got:?}");
        assert_eq!(crate::session::failed_so_far(), prior, "radius {radius}");
    }
}

#[test]
fn a_cancelled_install_keeps_a_concurrent_move() {
    let plate = crate::make_box([0.; 3], [40., 30., 6.]).unwrap();
    let selected = plate.content();
    let (built, seen) = plate.copy_counted().unwrap();
    moved(&plate);
    let at = plate.content();
    let token = crate::cancel::CancelToken::new();
    token.cancel();
    crate::cancel::within(&token, || {
        assert_eq!(
            plate.take_from_same(&built, &selected),
            Err(Error::Cancelled)
        );
        assert_eq!(
            plate.take_from_unchanged(&built, seen),
            Err(Error::Cancelled)
        );
    });
    assert_eq!(plate.content(), at);
}

#[test]
fn a_new_blend_cannot_select_an_unfinished_body() {
    let plate = crate::make_box([0.; 3], [40., 30., 6.]).unwrap();
    let interrupted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _guard = plate.lock();
        panic!("lost the editor");
    }));
    assert!(interrupted.is_err() && plate.is_poisoned());
    let prior = crate::session::failed_so_far();
    for kind in [Blend::Round, Blend::Chamfer] {
        assert!(matches!(
            blend(&plate, kind, &[0], &[1.], &[], Corners::Filled),
            Err(Error::Internal(reason)) if reason.contains("left unfinished")
        ));
    }
    assert!(matches!(
        chamfer_sides_facing(&plate, &[0], 1., ChamferSecond::Distance(1.), [1., 0., 0.]),
        Err(Error::Internal(reason)) if reason.contains("left unfinished")
    ));
    assert_eq!(crate::session::failed_so_far(), prior);
}

#[test]
fn a_poisoned_selection_refuses_both_copy_orders() {
    let plate = crate::make_box([0.; 3], [40., 30., 6.]).unwrap();
    let selected = plate.content();
    let order = plate.own_order();
    assert_eq!(
        native_places(&plate, &selected, None, &[3, 0, 3]).unwrap(),
        Some(vec![3, 0, 3])
    );
    assert_eq!(
        native_places(&plate, &selected, None, &[order.edges.len()]).unwrap(),
        None
    );
    let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _guard = plate.lock();
        panic!("lost the editor");
    }));
    assert!(panic.is_err() && plate.is_poisoned());
    let mut at = selected.clone();
    assert_eq!(
        read_selection("poisoned", &plate, &mut at, |_, _| Ok(())),
        Err(Error::ChangedMeanwhile)
    );
    let token = crate::cancel::CancelToken::new();
    token.cancel();
    crate::cancel::within(&token, || {
        assert_eq!(
            read_selection("cancelled", &plate, &mut at, |_, _| Ok(())),
            Err(Error::Cancelled)
        );
        assert!(matches!(
            copy_for_picks(&plate, &selected, None),
            Err(Error::Cancelled)
        ));
    });
    let prior = crate::session::failed_so_far();
    assert!(matches!(plate.copy(), Err(Error::Internal(_))));
    assert_eq!(crate::session::failed_so_far(), prior);
    assert!(matches!(
        plate.copy_with_order(&order),
        Err(Error::Internal(_))
    ));
    assert_eq!(
        native_places(&plate, &selected, None, &[0]),
        Err(Error::ChangedMeanwhile)
    );
    for picks in [None, Some(&order)] {
        assert!(matches!(
            copy_for_picks(&plate, &selected, picks),
            Err(Error::ChangedMeanwhile)
        ));
        let got = band_features::round_over(
            &plate,
            &selected,
            picks,
            Blend::Round,
            &[0],
            &[1.],
            |_, _| panic!("a poisoned selection cannot be used"),
        );
        assert_eq!(got, Err(Error::ChangedMeanwhile));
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
