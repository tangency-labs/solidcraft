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
