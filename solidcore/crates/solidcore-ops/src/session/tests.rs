//! The session's guards: each test fails without the guard it names.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use solidcore::SolidError;

use super::*;
use crate::make_box;

fn all_fixes() {
    set_thread_fixes(UpstreamFixes::NAMES.iter().copied()).unwrap();
}

/// The hook is process-wide: the tests that install one take turns.
pub(crate) static HOOKED: Mutex<()> = Mutex::new(());

#[test]
fn a_panic_is_an_error_and_the_kernel_is_fresh_after() {
    all_fixes();
    assert!(!in_call());
    let r: Result<()> = run("test", |_| panic!("boom"));
    assert!(
        matches!(r, Err(Error::Internal(ref m)) if m.contains("boom")),
        "{r:?}"
    );
    assert!(matches!(crash_test(), Err(Error::Internal(ref m)) if m.contains("crash test")));
    assert!(make_box([0.0; 3], [1.0; 3]).is_ok());
    assert!(!in_call());
    let inside = run("inside", |_| {
        Ok(in_call() && current_call().as_deref() == Some("inside"))
    })
    .unwrap();
    assert!(inside);
}

/// A shell with a dome's rim that ends at splits is made first as it was before such rims were kept,
/// where a try at it holds every rim so; one that does not stand is made by the next way the kernel
/// names, at last by the one from before, and that is the answer, a refusal too. Where no try needed
/// such a rim that is the first answer, and only a dome that lies otherwise than its wall is placed
/// and the shell made once more. No other shell is made twice (tangency-labs/solidcraft#46125).
#[test]
fn a_shell_with_a_split_rim_is_made_again_only_where_it_does_not_stand() {
    use SplitRim::{AsItLies, InTheWay, Placed, PlacedLast, Unneeded};
    // the ways asked for, and the answer, for a shell that comes out by `builds` alone, on a body
    // whose rim needs its splits to be held or not, on a dome placed about its wall's axis or not
    let tries = |needs: bool, leans: bool, builds: Option<SplitRim>| {
        let mut asked = Vec::new();
        let answer = settling_split_rims(
            || {
                let way = split_rim_way();
                asked.push(way);
                let rims = solidcore::kernel::SplitRims::default();
                rims.begin(way);
                if rims.sought() && needs {
                    rims.keep();
                }
                if rims.sought() && leans {
                    rims.lean();
                }
                if let Some(next) = rims.next_way() {
                    note_split_rim(next);
                }
                if builds == Some(way) {
                    Ok(way)
                } else {
                    Err(way)
                }
            },
            std::result::Result::is_ok,
        );
        assert_eq!(split_rim_way(), InTheWay, "left on");
        (asked, answer)
    };
    for (needs, leans, ways, refusal) in [
        // no such rim: the one try, whatever comes of it
        (false, false, vec![Unneeded], Unneeded),
        (false, true, vec![Unneeded, PlacedLast], Unneeded),
        (true, false, vec![Unneeded, AsItLies, InTheWay], InTheWay),
        (
            true,
            true,
            vec![Unneeded, AsItLies, Placed, InTheWay],
            InTheWay,
        ),
    ] {
        for (i, &way) in ways.iter().enumerate() {
            assert_eq!(
                tries(needs, leans, Some(way)),
                (ways[..=i].to_vec(), Ok(way)),
                "{needs} {leans}"
            );
        }
        assert_eq!(
            tries(needs, leans, None),
            (ways, Err(refusal)),
            "{needs} {leans}"
        );
    }
}

/// The open pieces of a dome are joined once before the tries at the joined body
/// (tangency-labs/solidcraft#46240). A rim that join kept goes for kept in each of them, so that none
/// is given up for want of it, and in no try after them (tangency-labs/solidcraft#46125).
#[test]
fn a_rim_kept_by_a_join_is_kept_in_each_try_at_the_joined_body() {
    let rims = solidcore::kernel::SplitRims::default();
    rims.begin(SplitRim::AsItLies);
    for kept in [true, false] {
        rims.next_try();
        if kept {
            rims.keep();
        }
        rims.joined_first(true);
        for _ in 0..2 {
            rims.next_try();
            assert_eq!(rims.given_up(), !kept);
            assert_eq!(rims.kept_by_join(), kept);
        }
        rims.joined_first(false);
        rims.next_try();
        assert!(rims.given_up() && !rims.kept_by_join());
    }
}

/// After a panic the kernel is replaced (a mark the panicking call left on it is gone, and the
/// tolerance it changed is the default again) and its fixes are the application's.
#[test]
fn the_kernel_after_a_panic_is_configured_as_before() {
    in_own_process(
        "session::tests::the_kernel_after_a_panic_is_configured_as_before",
        || {
            all_fixes();
            let r: Result<()> = run("panics part way", |k| {
                k.tolerances.zone_tol_3d = 7.0;
                k.upstream_ub_passed.push("marker");
                panic!("part way")
            });
            assert!(matches!(r, Err(Error::Internal(_))));
            let default_zone = solidcore::Tolerances::default().zone_tol_3d;
            let after = run("after", |k| {
                Ok(Some((
                    k.tolerances.zone_tol_3d,
                    k.upstream_ub_passed.is_empty(),
                    k.fixes == UpstreamFixes::all(),
                )))
            })
            .unwrap();
            assert_eq!(after, Some((default_zone, true, true)));
        },
    );
}

/// Seven sample points of a face of a 1 x 2 x 3 box made on `k`: what a call's random draws
/// decide (each point's place across the face is dithered by one draw).
fn sampled(k: &mut Kernel) -> solidcore::Result<Vec<[f64; 2]>> {
    use solidcore::math::Point3;
    let mut b = solidcore::primitive::api_primitives::create_box(
        k,
        Point3::new(0.0, 0.0, 0.0),
        1.0,
        2.0,
        3.0,
    )?;
    let f = solidcore::topology::brep::faces(&b, None)?[0];
    let points = solidcore::topology::face::p2::points_in_face(k, &mut b, f, 7)?;
    Ok(points.uv.iter().map(|uv| [uv.x, uv.y]).collect())
}

/// Every call draws from the start of the default seed's sequence: a call that draws changes
/// nothing for the call that takes that kernel next, whose draws are a fresh kernel's.
#[test]
fn a_call_draws_the_same_whatever_ran_on_its_kernel_before() {
    all_fixes();
    let expected = sampled(&mut Kernel::new(&KernelOptions::default())).unwrap();
    assert_eq!(expected.len(), 7);
    let draws = |call| run(call, |k| sampled(k).map(Some)).unwrap();
    assert_eq!(draws("draws first"), Some(expected.clone()));
    let more = run("draws more", |k| Ok(sampled(k)?.len() + sampled(k)?.len()));
    assert_eq!(more.unwrap(), 14);
    assert_eq!(draws("draws after"), Some(expected));
}

/// A solid test on an operand changes nothing in what the operation that follows draws, so it
/// draws the same as on an operand that brought its proof. The operand is a box with a void
/// inside: the test of which shell is the inner one draws.
#[test]
fn a_solid_test_of_an_operand_moves_no_random_draw() {
    use crate::body::Expect;
    all_fixes();
    let hollow = crate::boolean::boolean(
        make_box([0.0; 3], [10.0, 10.0, 10.0]).unwrap(),
        crate::make_sphere([5.0, 5.0, 5.0], 2.0).unwrap(),
        crate::BooleanOp::Subtract,
    )
    .unwrap()
    .unwrap();
    let unmoved = run("tests its operand", |k| {
        let before = sampled(k)?;
        let (mut operand, _proof) = hollow.take_held();
        let solid = Expect::of(k, &mut operand)?.solid();
        Ok(solid && sampled(k)? == before)
    });
    assert!(unmoved.unwrap());
}

/// A boolean that fails part way leaves its kernel's context saying that one is under way. The
/// next call on that kernel starts without it: with it left on, a slide's union came out with
/// another trim point in some runs, by which kernel it was handed.
#[test]
fn a_boolean_that_failed_is_not_under_way_in_the_next_call() {
    all_fixes();
    for _ in 0..20 {
        let failed: Result<()> = run("fails", |k| {
            k.context.set_doing_boolean(true);
            Err(SolidError::invalid_input("test", "failed part way"))
        });
        assert!(failed.is_err());
        assert!(run("next", |k| Ok(!k.context.doing_boolean())).unwrap());
    }
}

/// A call that fails with a kernel error leaves the kernel's own words for the thread to
/// take, once: the typed error keeps only the kernel's kind. A call that ends well leaves none.
#[test]
fn a_kernel_failure_leaves_its_own_words_to_take() {
    all_fixes();
    drop(take_failure_detail());
    let kernel = SolidError::invalid_input("the routine", "what was wrong");
    let words = kernel.to_string();
    let r: Result<()> = run("fails", move |_| Err(kernel));
    assert_eq!(
        r,
        Err(Error::Refused {
            operation: "the routine",
            reason: "what was wrong"
        })
    );
    assert_eq!(take_failure_detail(), Some(words));
    assert_eq!(take_failure_detail(), None, "taken once");
    run("ends well", |_| Ok(())).unwrap();
    assert_eq!(take_failure_detail(), None);
}

/// solidcraft#29646: a call that types a kernel error into a bare status itself and keeps its
/// words leaves them to take, as a call failing with the kernel's error does. Words a call kept
/// are not its detail when it refuses with something else, or with a status typed from another
/// kernel error last; nor are they a later call's.
#[test]
fn a_bare_status_typed_inside_a_call_leaves_the_words_it_kept() {
    all_fixes();
    drop(take_failure_detail());
    let kernel = SolidError::sm_err("the routine");
    let words = kernel.to_string();
    let r: Result<Result<()>> = run("keeps", move |_| {
        keep_words(&kernel);
        Ok(Err(status(kernel)))
    });
    assert!(r.unwrap().unwrap_err().is_generic_kernel_failure());
    assert_eq!(take_failure_detail(), Some(words));

    // kept, then given up for a refusal of the call's own
    let r: Result<Result<()>> = run("refuses otherwise", |_| {
        let kernel = SolidError::sm_err("the routine");
        keep_words(&kernel);
        drop(status(kernel));
        Ok(Err(Error::NoRoom))
    });
    assert_eq!(r.unwrap(), Err(Error::NoRoom));
    assert_eq!(take_failure_detail(), None);

    // kept for one kernel error, the status typed from another
    let r: Result<Result<()>> = run("another", |_| {
        keep_words(&SolidError::sm_err("the routine"));
        Ok(Err(status(SolidError::sm_err("another routine"))))
    });
    assert!(r.unwrap().unwrap_err().is_generic_kernel_failure());
    assert_eq!(take_failure_detail(), None);

    // not kept: the bare status alone, as before
    let r: Result<Result<()>> = run("bare", |_| {
        Ok(Err(status(SolidError::sm_err("the routine"))))
    });
    assert!(r.unwrap().unwrap_err().is_generic_kernel_failure());
    assert_eq!(take_failure_detail(), None);
}

/// A call that fails with a kernel error has the kernel's code: its kind's number and its
/// operation, on the call; taken once, like the kernel's words.
#[test]
fn a_kernel_failure_leaves_its_code_to_take() {
    all_fixes();
    let _ = take_failure_code();
    let r: Result<()> = run("fails", |_| {
        Err(SolidError::invalid_input("the routine", "what was wrong"))
    });
    assert!(r.is_err());
    let code = FailureCode {
        call: "fails",
        kind: solidcore::error::ErrorKind::InvalidInput.code(),
        operation: "the routine",
        class: ErrorClass::Unclassed,
    };
    assert_eq!(take_failure_code(), Some(code));
    assert_eq!(take_failure_code(), None, "taken once");
    run("ends well", |_| Ok(())).unwrap();
    assert_eq!(take_failure_code(), None);
    assert_eq!(
        code.to_string(),
        format!("fails · {} · the routine", code.kind)
    );
}

/// A refusal a call's answer carries keeps the code of the kernel error it is, as ops typed
/// it; a refusal ops decided itself is [`FailureCode::OPS`] with its variant's name, even after
/// the call typed a kernel error it did not refuse with; a panic is ops' `Internal`; a
/// cancellation is no failure and leaves no code.
#[test]
fn a_refusal_keeps_the_kernel_code_it_came_from() {
    all_fixes();
    let _ = take_failure_code();
    let r: Result<Result<()>> = run("refuses", |_| {
        Ok(Err(status(SolidError::invalid_input("the routine", "no"))))
    });
    assert!(matches!(r, Ok(Err(Error::Refused { .. }))));
    assert_eq!(
        take_failure_code(),
        Some(FailureCode {
            call: "refuses",
            kind: solidcore::error::ErrorKind::InvalidInput.code(),
            operation: "the routine",
            class: ErrorClass::Unclassed,
        })
    );
    let r: Result<Result<()>> = run("refuses itself", |_| {
        // a kernel error typed and dropped: not what the call refuses with
        drop(status(SolidError::invalid_input("the routine", "no")));
        Ok(Err(Error::NoEffect))
    });
    assert_eq!(r, Ok(Err(Error::NoEffect)));
    assert_eq!(
        take_failure_code(),
        Some(FailureCode {
            call: "refuses itself",
            kind: FailureCode::OPS,
            operation: "NoEffect",
            class: ErrorClass::Unclassed,
        })
    );
    let r: Result<Result<()>> = run("refuses mesh", |_| {
        Ok(Err(Error::Mesh("uncertified fitted profile".into())))
    });
    assert_eq!(r, Ok(Err(Error::Mesh("uncertified fitted profile".into()))));
    assert_eq!(
        take_failure_code(),
        Some(FailureCode {
            call: "refuses mesh",
            kind: FailureCode::OPS,
            operation: "Mesh",
            class: ErrorClass::Unclassed,
        })
    );
    let r: Result<()> = run("panics", |_| panic!("on purpose"));
    assert!(matches!(r, Err(Error::Internal(_))));
    assert_eq!(
        take_failure_code(),
        Some(FailureCode {
            call: "panics",
            kind: FailureCode::OPS,
            operation: "Internal",
            class: ErrorClass::Unclassed,
        })
    );
    let token = CancelToken::new();
    token.cancel();
    let r: Result<()> = crate::cancel::within(&token, || run("cancelled", |_| Ok(())));
    assert_eq!(r, Err(Error::Cancelled));
    assert_eq!(take_failure_code(), None);
}

/// A call's code carries the class solidcore gives the kernel error it failed with, read down
/// its cause chain, whether the call fails with it or its answer refuses with it as ops typed
/// it: a refusal, a defect, a port failure; a kind solidcore does not class, and a failure ops
/// decided itself, are unclassed.
#[test]
fn a_failure_code_carries_the_kernels_class_of_its_error() {
    use solidcore::blend::fillet_executive::NoRoomReason;
    use solidcore::error::blend::BlendFailure;
    use solidcore::error::{Failure, Reason};

    all_fixes();
    let _ = take_failure_code();
    let refusal = || {
        Failure::new(
            "test::blend",
            BlendFailure::NoRoom(NoRoomReason::BallDoesNotFit),
        )
        .into_error()
    };
    let defect = || Failure::new("test::blend", BlendFailure::StageFailed).into_error();
    let over = |cause: SolidError| {
        Failure::new("test::stage", Reason::Failed("a stage failed"))
            .caused_by(cause)
            .into_error()
    };
    let failing: Vec<(SolidError, ErrorClass)> = vec![
        (refusal(), ErrorClass::Refusal),
        (over(refusal()), ErrorClass::Refusal),
        (defect(), ErrorClass::Defect),
        (
            SolidError::unported("test::callee", "test.unit"),
            ErrorClass::PortFailure,
        ),
        (
            SolidError::port_invariant("test::invariant", "broken"),
            ErrorClass::PortFailure,
        ),
        (SolidError::sm_err("test::status"), ErrorClass::Unclassed),
        (
            SolidError::invalid_input("test::input", "bad"),
            ErrorClass::Unclassed,
        ),
    ];
    for (e, class) in failing {
        let (kind, operation) = (e.kind().code(), e.operation());
        let r: Result<()> = run("fails", |_| Err(e.clone()));
        assert!(r.is_err(), "{e:?}");
        let code = take_failure_code();
        assert_eq!(
            code,
            Some(FailureCode {
                call: "fails",
                kind,
                operation,
                class
            }),
            "{e:?}"
        );
        // the same error, as ops typed it, refused in the call's answer
        let r: Result<Result<()>> = run("refuses", |_| Ok(Err(status(e.clone()))));
        assert!(matches!(r, Ok(Err(_))), "{e:?}");
        assert_eq!(take_failure_code().map(|c| c.class), Some(class), "{e:?}");
    }
    let r: Result<Result<()>> = run("refuses itself", |_| Ok(Err(Error::NoEffect)));
    assert_eq!(r, Ok(Err(Error::NoEffect)));
    assert_eq!(
        take_failure_code().map(|c| c.class),
        Some(ErrorClass::Unclassed)
    );
}

/// An attempt a call tries and gives up after its refusal was noted puts the note back: the
/// refusal it returns keeps the code of the kernel error it was typed from, not the attempt's.
#[test]
fn a_given_up_attempt_leaves_the_refusals_code() {
    all_fixes();
    let _ = take_failure_code();
    let r: Result<Result<()>> = run("tries again", |_| {
        let refusal = status(SolidError::invalid_input("the first pass", "no"));
        let note = note();
        // the attempt notes its own kernel error, of the same variant, and is given up
        drop(status(SolidError::invalid_input(
            "the attempt",
            "no either",
        )));
        note_back(note);
        Ok(Err(refusal))
    });
    assert!(matches!(
        r,
        Ok(Err(Error::Refused {
            operation: "the first pass",
            ..
        }))
    ));
    assert_eq!(
        take_failure_code().map(|c| c.operation),
        Some("the first pass")
    );
}

/// A panicking failure callback loses nothing of the call's result.
#[test]
fn a_panicking_hook_keeps_the_calls_result() {
    let _turn = HOOKED.lock().unwrap_or_else(PoisonError::into_inner);
    all_fixes();
    set_failure_hook(Some(Arc::new(|_: &Failure<'_>| panic!("the hook panics"))));
    let b = make_box([0.0; 3], [1.0; 3]).unwrap();
    let r: Result<()> = with_body("refused", &b, |_, _| {
        Err(SolidError::invalid_input("test", "refused"))
    });
    set_failure_hook(None);
    assert_eq!(
        r,
        Err(Error::Refused {
            operation: "test",
            reason: "refused"
        })
    );
    assert_eq!(b.counts().unwrap(), [6, 12, 8]);
}

/// Ops called from the failure callback, or from inside a kernel call, is refused, not a
/// deadlock.
#[test]
fn reentry_is_refused() {
    let _turn = HOOKED.lock().unwrap_or_else(PoisonError::into_inner);
    all_fixes();
    let seen: Arc<Mutex<Vec<Result<Body>>>> = Arc::default();
    let s = Arc::clone(&seen);
    set_failure_hook(Some(Arc::new(move |f: &Failure<'_>| {
        if f.call == "refused for reentry" {
            s.lock().unwrap().push(make_box([0.0; 3], [1.0; 3]));
        }
    })));
    let r: Result<()> = run("refused for reentry", |_| {
        Err(SolidError::invalid_input("test", "refused"))
    });
    set_failure_hook(None);
    assert!(r.is_err());
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].as_ref().err(), Some(&Error::Reentered));
    let inner = run("outer", |_| Ok(Some(make_box([0.0; 3], [1.0; 3]).err()))).unwrap();
    assert_eq!(inner, Some(Some(Error::Reentered)));
}

/// A panic in a call that only reads a body leaves the body usable: it still saves.
#[test]
fn a_read_only_panic_leaves_the_body_usable() {
    all_fixes();
    let b = make_box([0.0; 3], [1.0; 3]).unwrap();
    let r: Result<()> = read_body("reads and panics", &b, |_, _| panic!("reader"));
    assert!(matches!(r, Err(Error::Internal(_))));
    let r: Result<()> = measure_body("measures and panics", &b, |_, _| panic!("measure"));
    assert!(matches!(r, Err(Error::Internal(_))));
    let bytes = b.to_smb(false).unwrap();
    assert_eq!(
        Body::from_smb(bytes, false).unwrap().counts().unwrap(),
        [6, 12, 8]
    );
}

/// A failed call hands its name, its reason and its inputs as `.smb` bytes to the callback; a
/// body whose edit panicked is put back first, so it is written as it came in, and stays usable.
#[test]
fn a_failed_call_reaches_the_hook_with_its_consistent_inputs() {
    in_own_process(
        "session::tests::a_failed_call_reaches_the_hook_with_its_consistent_inputs",
        || {
            type Seen = Vec<(
                String,
                String,
                Vec<(&'static str, std::result::Result<Vec<u8>, String>)>,
            )>;
            let _turn = HOOKED.lock().unwrap_or_else(PoisonError::into_inner);
            all_fixes();
            let seen: Arc<Mutex<Seen>> = Arc::default();
            let s = Arc::clone(&seen);
            set_failure_hook(Some(Arc::new(move |f: &Failure<'_>| {
                if f.call.starts_with("on purpose") {
                    s.lock()
                        .unwrap()
                        .push((f.call.to_owned(), f.why.to_owned(), f.inputs.clone()));
                }
            })));
            let b = make_box([0.0; 3], [1.0; 3]).unwrap();
            let r: Result<()> = with_body("on purpose: refused", &b, |_, _| {
                Err(SolidError::invalid_input("test", "refused"))
            });
            assert_eq!(
                r,
                Err(Error::Refused {
                    operation: "test",
                    reason: "refused"
                })
            );
            let edited = make_box([0.0; 3], [1.0; 3]).unwrap();
            let r: Result<()> = with_body("on purpose: panics editing", &edited, |_, br| {
                let v = br.vertex_list()[0];
                br.vertex_mut(v)?.point = solidcore::Vec3::new(9.0, 9.0, 9.0);
                panic!("half way")
            });
            set_failure_hook(None);
            assert!(matches!(r, Err(Error::Internal(_))));
            assert_eq!(edited.counts().unwrap(), [6, 12, 8]);
            let seen = seen.lock().unwrap();
            assert_eq!(seen.len(), 2);
            let (call, why, inputs) = &seen[0];
            assert_eq!(call, "on purpose: refused");
            assert!(why.contains("test: refused"), "{why}");
            assert_eq!(inputs[0].0, "brep");
            let back = Body::from_smb(inputs[0].1.clone().unwrap(), false).unwrap();
            assert_eq!(back.counts().unwrap(), [6, 12, 8]);
            let unedited = make_box([0.0; 3], [1.0; 3]).unwrap().to_smb(false).unwrap();
            assert_eq!(seen[1].2[0].1.as_ref().unwrap(), &unedited);
            assert_eq!(edited.to_smb(false).unwrap(), unedited);
        },
    );
}

type Written = Vec<std::result::Result<Vec<u8>, String>>;

/// A call that consumes its operand reports it as it came in, not the empty body it leaves.
#[test]
fn a_consuming_call_reports_its_operands_as_they_came() {
    let _turn = HOOKED.lock().unwrap_or_else(PoisonError::into_inner);
    all_fixes();
    let seen: Arc<Mutex<Written>> = Arc::default();
    let s = Arc::clone(&seen);
    set_failure_hook(Some(Arc::new(move |f: &Failure<'_>| {
        if f.call == "on purpose: consumes" {
            s.lock()
                .unwrap()
                .extend(f.inputs.iter().map(|(_, b)| b.clone()));
        }
    })));
    let b = make_box([0.0; 3], [1.0; 3]).unwrap();
    let r: Result<()> = run_taking("on purpose: consumes", &[("brep", &b)], |_| {
        let taken = std::mem::replace(&mut *b.lock(), Brep::new_with_infinite_region()?);
        drop(taken);
        Err(SolidError::invalid_input("test", "refused"))
    });
    set_failure_hook(None);
    assert!(r.is_err());
    let seen = seen.lock().unwrap();
    let back = Body::from_smb(seen[0].clone().unwrap(), false).unwrap();
    assert_eq!(back.counts().unwrap(), [6, 12, 8]);
}

/// A configuration-sensitive test gets its own process, so corpus tests cannot replace its
/// process-wide fixes between session calls. Child completion, rather than elapsed time,
/// determines the result. The child runs the same test body exactly once.
/// The kernel a call panicked on never goes back to the idle kernels, so no later call is handed
/// it; the kernel a call finished on does go back, mark and all, and the next call on the thread
/// takes it (which shows the check below looks where a kernel would be).
#[test]
fn a_kernel_that_panicked_is_never_handed_to_another_call() {
    in_own_process(
        "session::tests::a_kernel_that_panicked_is_never_handed_to_another_call",
        || {
            const MARK: &str = "pool marker";
            all_fixes();
            let marked = |k: &Kernel| k.upstream_ub_passed.contains(&MARK);
            let idle_marked = || IDLE.lock().unwrap().iter().filter(|k| marked(k)).count();

            run("marks and finishes", |k| {
                k.upstream_ub_passed.push(MARK);
                Ok(())
            })
            .unwrap();
            assert_eq!(idle_marked(), 1, "a finished call's kernel is idle again");
            assert!(run("takes it", |k| Ok(marked(k))).unwrap());
            run("clears the mark", |k| {
                k.upstream_ub_passed.retain(|m| *m != MARK);
                Ok(())
            })
            .unwrap();
            assert_eq!(idle_marked(), 0);

            let r: Result<()> = run("marks and panics", |k| {
                k.upstream_ub_passed.push(MARK);
                panic!("part way")
            });
            assert!(matches!(r, Err(Error::Internal(_))), "{r:?}");
            assert_eq!(idle_marked(), 0, "the kernel that panicked is not idle");
            for _ in 0..4 {
                assert!(!run("after", |k| Ok(marked(k))).unwrap());
            }
            assert_eq!(idle_marked(), 0);
        },
    );
}

fn in_own_process(test: &str, f: impl FnOnce()) {
    const CHILD: &str = "SOLIDCORE_SESSION_TEST_CHILD";
    if std::env::var(CHILD).as_deref() == Ok(test) {
        f();
        return;
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test, "--nocapture", "--test-threads=1"])
        .env(CHILD, test)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "{test}: {}\n{stdout}\n{stderr}",
        output.status
    );
    assert!(
        stdout.contains("1 passed"),
        "child must execute the selected test: {stdout}"
    );
}

/// Two threads with different fixes run alternating calls on the one kernel, each with its own
/// from its first call to its last: the race #2983 was.
#[test]
fn a_threads_fixes_are_its_own_call_by_call() {
    use std::sync::Barrier;
    let turns = Arc::new(Barrier::new(2));
    let thread = |on: &'static [&'static str]| {
        let turns = Arc::clone(&turns);
        std::thread::spawn(move || {
            set_thread_fixes(on.iter().copied()).unwrap();
            assert_eq!(fixes(), on);
            let mut want = UpstreamFixes::default();
            for name in on {
                *want.flag_mut(name).unwrap() = true;
            }
            let mut own = true;
            for _ in 0..16 {
                turns.wait();
                own &= run("reads its fixes", |k| Ok(k.fixes == want)).unwrap();
            }
            assert!(own);
        })
    };
    let first = thread(&UpstreamFixes::NAMES[..1]);
    let second = thread(&UpstreamFixes::NAMES[1..2]);
    first.join().unwrap();
    second.join().unwrap();
    // an unknown name changes nothing, on this thread either
    all_fixes();
    assert!(set_thread_fixes(["no_such_fix"]).is_err());
    assert_eq!(fixes(), UpstreamFixes::NAMES);
}

/// A thread's own fixes are invisible to the threads that named none, which run with the
/// process's: a test that names fixes cannot change what a test beside it runs with.
#[test]
fn a_threads_fixes_do_not_reach_other_threads() {
    // the process's selection before any thread names its own: read after, a leak of the
    // thread's fixes into the process would be read back as the process's
    let process = FIXES.lock().unwrap().unwrap_or_default();
    std::thread::spawn(|| {
        set_thread_fixes(UpstreamFixes::NAMES.iter().copied()).unwrap();
        assert_eq!(fixes(), UpstreamFixes::NAMES);
    })
    .join()
    .unwrap();
    assert_eq!(FIXES.lock().unwrap().unwrap_or_default(), process);
    let beside_is_the_process =
        std::thread::spawn(move || run("reads its fixes", |k| Ok(k.fixes == process)).unwrap())
            .join()
            .unwrap();
    assert!(beside_is_the_process);
}

/// Work run under a thread's settings ([`ThreadSettings`]) runs with the process's fixes where
/// that thread named none, also on a thread that named its own, which has them back after it.
#[test]
fn settings_of_a_thread_without_fixes_set_aside_the_worker_threads_own() {
    let process = FIXES.lock().unwrap().unwrap_or_default();
    let none = std::thread::spawn(ThreadSettings::here).join().unwrap();
    std::thread::spawn(move || {
        all_fixes();
        let reads = || run("reads its fixes", |k| Ok(k.fixes == process)).unwrap();
        assert!(none.within(reads));
        assert_eq!(fixes(), UpstreamFixes::NAMES);
    })
    .join()
    .unwrap();
}

/// Setting the fixes from inside a kernel call (an application's provenance rule runs in one)
/// is refused, not a wait on the kernel the call holds.
#[test]
fn setting_the_fixes_inside_a_call_is_refused() {
    all_fixes();
    let r = run("sets the fixes", |k| {
        let before = k.fixes;
        let refusal = set_fixes([]).err();
        Ok(Some((refusal, k.fixes == before)))
    });
    assert_eq!(r, Ok(Some((Some(FixesRefused::Reentered), true))));
}

/// The callback a failure reports to is the one installed when the call started: one installed
/// while a consuming call runs never sees that call's emptied operands.
#[test]
fn a_hook_installed_during_a_call_is_not_that_calls() {
    let _turn = HOOKED.lock().unwrap_or_else(PoisonError::into_inner);
    all_fixes();
    set_failure_hook(None);
    let seen: Arc<Mutex<Written>> = Arc::default();
    let s = Arc::clone(&seen);
    let b = make_box([0.0; 3], [1.0; 3]).unwrap();
    let r: Result<()> = run_taking("on purpose: hooked late", &[("brep", &b)], |_| {
        set_failure_hook(Some(Arc::new(move |f: &Failure<'_>| {
            if f.call == "on purpose: hooked late" {
                s.lock()
                    .unwrap()
                    .extend(f.inputs.iter().map(|(_, b)| b.clone()));
            }
        })));
        *b.lock() = Brep::new_with_infinite_region()?;
        Err(SolidError::invalid_input("test", "refused"))
    });
    set_failure_hook(None);
    assert!(r.is_err());
    assert!(
        seen.lock().unwrap().is_empty(),
        "the late hook saw the call"
    );
}

/// A failure reports a caller-held input as unwritten while the caller still owns the guard.
/// The report's contents and the call's return decide this test, not a scheduling deadline.
#[test]
fn a_held_input_is_reported_not_waited_for() {
    let _turn = HOOKED.lock().unwrap_or_else(PoisonError::into_inner);
    all_fixes();
    let seen: Arc<Mutex<Written>> = Arc::default();
    let s = Arc::clone(&seen);
    set_failure_hook(Some(Arc::new(move |f: &Failure<'_>| {
        if f.call == "on purpose: held" {
            s.lock()
                .unwrap()
                .extend(f.inputs.iter().map(|(_, b)| b.clone()));
        }
    })));
    let b = make_box([0.0; 3], [1.0; 3]).unwrap();
    let held = b.lock();
    let r: Result<()> = run_on("on purpose: held", &[("brep", &b)], |_| {
        Err(SolidError::invalid_input("test", "refused"))
    });
    let seen = seen.lock().unwrap().clone();
    drop(held);
    set_failure_hook(None);
    assert_eq!(
        r,
        Err(Error::Refused {
            operation: "test",
            reason: "refused"
        })
    );
    assert!(
        matches!(&seen[..], [Err(why)] if why.contains("held")),
        "{seen:?}"
    );
}

/// A status error is no answer, unless a solidcore-side failure or a cancellation is in its cause
/// chain: then the call fails. (Each assertion on a chain fails when `answer` reads only the
/// error on top.)
#[test]
fn a_status_error_with_a_port_failure_or_cancellation_as_cause_fails_the_call() {
    use solidcore::error::{Failure, Reason};

    let wrap = |cause: SolidError| {
        Failure::new("test::stage", Reason::Failed("a stage failed"))
            .caused_by(cause)
            .into_error()
    };
    let status = wrap(SolidError::sm_err("test::inner"));
    assert!(status.sm_status().is_some());
    assert!(matches!(answer::<()>(Err(status)), Ok(None)));

    let unported = wrap(SolidError::unported("test::callee", "test.unit"));
    assert!(unported.sm_status().is_some());
    assert!(matches!(answer::<()>(Err(unported)), Err(e) if e.is_port_failure()));
    let deep = wrap(wrap(SolidError::unported("test::callee", "test.unit")));
    assert!(answer::<()>(Err(deep)).is_err());

    let cancelled = wrap(SolidError::cancelled("test::cancelled"));
    assert!(cancelled.sm_status().is_some() && !cancelled.is_port_failure());
    assert!(answer::<()>(Err(cancelled)).is_err());

    assert!(answer::<()>(Err(SolidError::invalid_input("test::input", "bad"))).is_err());

    // a blend certificate that spent its work budget is work given up, like a cancellation: it
    // fails the call, on top or as a cause, although its status alone is a status answer
    let given_up = || {
        Failure::new(
            "test::certificate",
            solidcore::error::blend::BlendFailure::NotCertified {
                halvings: 1,
                stations: 2,
            },
        )
        .into_error()
    };
    assert!(given_up().is_status_answer() && given_up().is_not_certified());
    assert!(matches!(answer::<()>(Err(given_up())), Err(e) if e.is_not_certified()));
    assert!(answer::<()>(Err(wrap(given_up()))).is_err());
}

/// The body's vertex points, in its order.
fn points(b: &Body) -> Vec<solidcore::Vec3> {
    let brep = b.lock();
    brep.vertex_list()
        .iter()
        .map(|&v| brep.vertex(v).unwrap().point)
        .collect()
}

/// A call whose token is cancelled already is refused before it reaches the kernel.
#[test]
fn a_cancelled_token_refuses_the_call_before_it_runs() {
    all_fixes();
    let token = CancelToken::new();
    token.cancel();
    let ran = Cell::new(false);
    let r: Result<()> = crate::cancel::within(&token, || {
        run("never runs", |_| {
            ran.set(true);
            Ok(())
        })
    });
    assert_eq!(r, Err(Error::Cancelled));
    assert!(!ran.get());
    assert!(
        make_box([0.0; 3], [1.0; 3]).is_ok(),
        "outside the scope calls run"
    );
}

/// The kernel polls the scope's token during the call: a cancel from another thread part way
/// is `Cancelled`, the body the call was editing is as it came in, nothing reaches the failure
/// callback, and the kernel the call ran on is replaced (the mark it left is gone).
#[test]
fn a_call_cancelled_part_way_leaves_its_body_and_no_kernel_state() {
    in_own_process(
        "session::tests::a_call_cancelled_part_way_leaves_its_body_and_no_kernel_state",
        || {
            all_fixes();
            let reported: Arc<Mutex<Vec<String>>> = Arc::default();
            let seen = Arc::clone(&reported);
            set_failure_hook(Some(Arc::new(move |f: &Failure<'_>| {
                seen.lock().unwrap().push(f.call.to_owned());
            })));
            let b = make_box([0.0; 3], [1.0; 3]).unwrap();
            let before = points(&b);
            let token = CancelToken::new();
            let r: Result<()> = crate::cancel::within(&token, || {
                with_body("cancelled part way", &b, |k, br| {
                    let v = br.vertex_list()[0];
                    br.vertex_mut(v)?.point = solidcore::Vec3::new(9.0, 9.0, 9.0);
                    k.upstream_ub_passed.push("marker");
                    // the application cancels from its own thread; the kernel's next check sees it
                    let other = token.clone();
                    std::thread::spawn(move || other.cancel()).join().unwrap();
                    k.check_cancelled("session::tests")
                })
            });
            set_failure_hook(None);
            assert_eq!(r, Err(Error::Cancelled));
            assert_eq!(before, points(&b), "the edit was put back");
            assert!(
                reported.lock().unwrap().is_empty(),
                "a cancellation is no failure"
            );
            let fresh = run("after", |k| {
                Ok(k.upstream_ub_passed.is_empty() && k.cancel.is_none())
            })
            .unwrap();
            assert!(fresh, "the kernel was replaced and carries no token");
        },
    );
}

/// A token cancelled while the call runs takes its result away even when the kernel finished
/// first: the edit goes, and the answer is `Cancelled`, never a result that came in late.
#[test]
fn a_result_finished_after_the_cancel_is_not_returned() {
    all_fixes();
    let b = make_box([0.0; 3], [1.0; 3]).unwrap();
    let token = CancelToken::new();
    let r: Result<()> = crate::cancel::within(&token, || {
        with_body("finished after the cancel", &b, |_, br| {
            let v = br.vertex_list()[0];
            br.vertex_mut(v)?.point = solidcore::Vec3::new(9.0, 9.0, 9.0);
            token.cancel();
            Ok(())
        })
    });
    assert_eq!(r, Err(Error::Cancelled));
    assert!(
        !points(&b).contains(&solidcore::Vec3::new(9.0, 9.0, 9.0)),
        "the edit was put back"
    );
    let r: Result<bool> = run("reads", |k| Ok(k.cancel.is_none()));
    assert_eq!(r, Ok(true), "the token is off the kernel after the call");
}

/// A call that spends its fuel part way stops at the kernel's next check with `OutOfFuel`, how
/// much it spent and was given; the body it was editing is as it came in, and the failure's code
/// is the kernel's out-of-fuel kind at the check that found the tank empty.
#[test]
fn a_call_out_of_fuel_part_way_stops_and_leaves_its_body() {
    all_fixes();
    let b = make_box([0.0; 3], [1.0; 3]).unwrap();
    let before = points(&b);
    let _ = take_failure_code();
    let r: Result<()> = crate::fuel::within(crate::fuel::Fuel::Limit(3), || {
        with_body("out of fuel part way", &b, |k, br| {
            let v = br.vertex_list()[0];
            br.vertex_mut(v)?.point = solidcore::Vec3::new(9.0, 9.0, 9.0);
            loop {
                k.check_cancelled("session::tests::loop")?;
            }
        })
    });
    assert_eq!(
        r,
        Err(Error::OutOfFuel {
            op: "out of fuel part way",
            spent: 4,
            limit: 3,
        })
    );
    assert_eq!(before, points(&b), "the edit was put back");
    assert_eq!(
        take_failure_code(),
        Some(FailureCode {
            call: "out of fuel part way",
            kind: solidcore::error::ErrorKind::OutOfFuel.code(),
            operation: "session::tests::loop",
            class: ErrorClass::Unclassed,
        })
    );
    let r: Result<bool> = run("reads", |k| Ok(k.cancel.is_none()));
    assert_eq!(r, Ok(true), "no tank is left on the kernel after the call");
}

/// A call within its fuel answers what it answers without fuel; one whose kernel swallows the
/// stop and finishes anyway still answers `OutOfFuel`, never a result built past its budget.
#[test]
fn fuel_takes_nothing_from_a_call_within_it_and_every_result_past_it() {
    all_fixes();
    let within = |n| {
        crate::fuel::within(crate::fuel::Fuel::Limit(n), || {
            run("polls five times", |k| {
                let mut stops = 0;
                for _ in 0..5 {
                    // a fallback that drops the stop and carries on, as no kernel code should
                    if k.check_cancelled("session::tests::swallowed").is_err() {
                        stops += 1;
                    }
                }
                Ok(stops)
            })
        })
    };
    assert_eq!(within(5), Ok(0));
    assert_eq!(
        within(4),
        Err(Error::OutOfFuel {
            op: "polls five times",
            spent: 5,
            limit: 4,
        })
    );
    // the application's cancel is a cancel, whatever fuel is left
    let token = CancelToken::new();
    let r: Result<()> = crate::cancel::within(&token, || {
        crate::fuel::within(crate::fuel::Fuel::Limit(100), || {
            run("cancelled with fuel left", |k| {
                token.cancel();
                k.check_cancelled("session::tests::cancel")
            })
        })
    });
    assert_eq!(r, Err(Error::Cancelled));
}

/// A real boolean: with no limit (the default) it builds, and given one unit it stops at the
/// kernel's first check past it with `OutOfFuel`, naming the call.
#[test]
fn a_boolean_out_of_fuel_is_refused_and_one_within_it_builds() {
    all_fixes();
    let pair = || {
        (
            make_box([0.0; 3], [2.0; 3]).unwrap(),
            make_box([1.0; 3], [2.0; 3]).unwrap(),
        )
    };
    let (a, b) = pair();
    let built = crate::boolean::boolean(a, b, crate::BooleanOp::Union)
        .unwrap()
        .expect("the union of two overlapping cubes");
    // two cubes of side 2 overlapping in a unit cube: 8 + 8 - 1
    let volume = built.volume(1e-10).unwrap();
    assert!((volume - 15.0).abs() < 1e-8, "{volume}");
    // the L-shaped steps of the union: 12 faces, 30 edges, 20 vertices (V - E + F = 2)
    assert_eq!(built.counts().unwrap(), [12, 30, 20]);
    let (a, b) = pair();
    let r = crate::fuel::within(crate::fuel::Fuel::Limit(1), || {
        crate::boolean::boolean(a, b, crate::BooleanOp::Union)
    });
    assert!(
        matches!(
            r,
            Err(Error::OutOfFuel {
                op: "SmApiBoolean",
                limit: 1,
                ..
            })
        ),
        "{r:?}"
    );
}

/// #30917: `fuel::counting` measures the fuel spent by finished (and limited) ops calls on this
/// thread, while leaving ordinary unlimited calls outside the scope without a counter on their
/// normal parallel path.
#[test]
fn counting_reports_fuel_spent_by_finished_and_limited_calls() {
    all_fixes();

    // Outside `counting`, an unlimited call attaches no cancel/poll token.
    assert_eq!(run("unlimited check", |k| Ok(k.cancel.is_none())), Ok(true));

    let poll_n = |n: usize| {
        run("polls n times", |k| {
            for _ in 0..n {
                k.check_cancelled("session::tests::poll_n")?;
            }
            Ok(())
        })
    };

    // Single call, multiple calls, and nested scopes.
    let (res, spent) = crate::fuel::counting(|| poll_n(5));
    assert_eq!(res, Ok(()));
    assert_eq!(spent, 5);

    let (inner_spent, outer_spent) = crate::fuel::counting(|| {
        poll_n(5).unwrap();
        let ((), inner) = crate::fuel::counting(|| {
            poll_n(3).unwrap();
        });
        poll_n(2).unwrap();
        inner
    });
    assert_eq!(inner_spent, 3);
    assert_eq!(outer_spent, 10);

    // `map_parallel` runs serially inside `counting` so every item's polls are counted.
    let (mapped, mapped_spent) =
        crate::fuel::counting(|| map_parallel(vec![2, 3, 4], |n| poll_n(n).map(|()| n)));
    assert_eq!(mapped, Ok(vec![2, 3, 4]));
    assert_eq!(mapped_spent, 9);

    // An active `Fuel::Limit` inside `counting` still enforces the limit and reports the fuel
    // spent both when it finishes and when it runs out.
    let (ok_lim, ok_spent) =
        crate::fuel::counting(|| crate::fuel::within(crate::fuel::Fuel::Limit(5), || poll_n(5)));
    assert_eq!(ok_lim, Ok(()));
    assert_eq!(ok_spent, 5);

    let (over_lim, over_spent) =
        crate::fuel::counting(|| crate::fuel::within(crate::fuel::Fuel::Limit(4), || poll_n(5)));
    assert_eq!(
        over_lim,
        Err(Error::OutOfFuel {
            op: "polls n times",
            spent: 5,
            limit: 4,
        })
    );
    assert_eq!(over_spent, 5);

    // Real boolean: the count reported by `counting` is deterministic and matches the exact
    // `Fuel::Limit` boundary (passes at `spent`, stops with `OutOfFuel` at `spent - 1`).
    let pair = || {
        (
            make_box([0.0; 3], [2.0; 3]).unwrap(),
            make_box([1.0; 3], [2.0; 3]).unwrap(),
        )
    };
    let (a, b) = pair();
    let (built, spent) =
        crate::fuel::counting(|| crate::boolean::boolean(a, b, crate::BooleanOp::Union));
    let built = built.unwrap().expect("union of overlapping cubes");
    assert!((built.volume(1e-10).unwrap() - 15.0).abs() < 1e-8);
    assert!(spent > 0, "boolean must spend fuel");

    let (a, b) = pair();
    let (built2, spent2) =
        crate::fuel::counting(|| crate::boolean::boolean(a, b, crate::BooleanOp::Union));
    assert!(built2.unwrap().is_some());
    assert_eq!(spent2, spent, "counted fuel must be deterministic");

    let (a, b) = pair();
    let at_limit = crate::fuel::within(crate::fuel::Fuel::Limit(spent), || {
        crate::boolean::boolean(a, b, crate::BooleanOp::Union)
    });
    assert!(
        at_limit.unwrap().is_some(),
        "boolean must finish at exact measured limit {spent}"
    );

    let (a, b) = pair();
    let below_limit = crate::fuel::within(crate::fuel::Fuel::Limit(spent - 1), || {
        crate::boolean::boolean(a, b, crate::BooleanOp::Union)
    });
    assert_eq!(
        below_limit.err(),
        Some(Error::OutOfFuel {
            op: "SmApiBoolean",
            spent,
            limit: spent - 1,
        })
    );

    // Outside `counting` again (and after a panic inside it), unlimited calls carry no counter.
    let _ = catch_unwind(|| crate::fuel::counting(|| panic!("boom")));
    assert_eq!(run("unlimited after", |k| Ok(k.cancel.is_none())), Ok(true));
}

/// Runs `f` on another thread and gives its answer: a failure here rather than a test that hangs
/// when `f` waits for a call that does not end. The limit is no measure of speed: `f` is free to
/// take all of it, and only a wait with no end fails.
fn answered<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx.recv_timeout(std::time::Duration::from_secs(120))
        .expect("this call waited for a call on another thread that has not ended")
}

/// A kernel call named `call` running on a thread of its own (a long fillet, say), once it has
/// started, until it is released.
fn call_held_open(
    call: &'static str,
) -> (
    std::sync::mpsc::Sender<()>,
    std::thread::JoinHandle<Result<()>>,
) {
    let (started, is_started) = std::sync::mpsc::channel();
    let (release, released) = std::sync::mpsc::channel::<()>();
    let held = std::thread::spawn(move || {
        run(call, |_| {
            let _ = started.send(());
            let _ = released.recv();
            Ok(())
        })
    });
    is_started.recv().unwrap();
    (release, held)
}

/// A long call on one body holds up no call on another: while one thread's kernel call runs,
/// another thread makes a body from its record and reads its box. Each thread's
/// [`current_call`] is its own.
#[test]
fn a_long_call_holds_up_no_call_on_another_body() {
    all_fixes();
    let (record, _) = make_box([1.0, 2.0, 3.0], [2.0, 3.0, 4.0])
        .unwrap()
        .to_record()
        .unwrap();
    let (release, held) = call_held_open("held open");
    let (bounds, beside) = answered(move || {
        let (b, _) = Body::from_record(&record, true).unwrap();
        (b.bounds().unwrap(), current_call())
    });
    let here = current_call();
    release.send(()).unwrap();
    held.join().unwrap().unwrap();
    assert_eq!(bounds, ([1.0, 2.0, 3.0], [3.0, 5.0, 7.0]));
    assert_eq!(beside, None, "the held call is not the other thread's");
    assert_eq!(here, None, "nor this one's");
}

/// Two threads compare the same two bodies in opposite orders, each call locking both: the
/// bodies are locked in one order whichever is named first, so neither call waits for good.
#[test]
fn calls_locking_two_bodies_in_opposite_orders_both_finish() {
    all_fixes();
    let a = Arc::new(make_box([0.0; 3], [1.0, 2.0, 3.0]).unwrap());
    let b = Arc::new(make_box([5.0, 0.0, 0.0], [1.0, 2.0, 3.0]).unwrap());
    let compare = |first: &Arc<Body>, second: &Arc<Body>| {
        let (first, second) = (Arc::clone(first), Arc::clone(second));
        std::thread::spawn(move || {
            (0..200)
                .map(|_| crate::prism::prism_equivalent(&first, &second).unwrap())
                .collect::<Vec<_>>()
        })
    };
    let (forward, backward) = answered(move || {
        let forward = compare(&a, &b);
        let backward = compare(&b, &a);
        (forward.join().unwrap(), backward.join().unwrap())
    });
    assert_eq!(
        forward, backward,
        "the comparison does not depend on the order"
    );
    assert!(forward.iter().all(|v| v.is_some() && *v == forward[0]));
}

/// A ring offset counts its ring as it commits it (#27064); the call around it may still not be
/// kept (refused, cancelled, out of fuel), and its edit then goes. The ring goes with it: a
/// refused call counts none, a kept one counts its own (from the review of #28584).
#[test]
fn a_call_not_kept_takes_back_the_rings_it_counted() {
    use solidcore::kernel::WorkCounters;
    let b = make_box([0.0; 3], [1.0; 3]).unwrap();
    let (r, rings) = counted(WorkCounters::cylinder_rings, || {
        with_body_proof("on purpose: refused after a ring", &b, |k, _, _, _| {
            k.work_counters.add_cylinder_ring();
            Ok(Err::<(), Error>(Error::Argument))
        })
    });
    assert_eq!(r, Ok(Err(Error::Argument)));
    assert_eq!(rings, 0, "the refused call's ring");
    let (r, rings) = counted(WorkCounters::cylinder_rings, || {
        with_body_proof("a ring kept", &b, |k, _, _, _| {
            k.work_counters.add_cylinder_ring();
            Ok(())
        })
    });
    assert_eq!(r, Ok(()));
    assert_eq!(rings, 1, "the kept call's ring");
}

/// #36862: an operation refused after a crossing was added is done once more with none added, and
/// its answer then is the answer, a refusal too. A result, a refusal without such a crossing
/// and stopped work are final.
#[test]
fn an_operation_refused_with_an_added_crossing_is_done_again_without() {
    let runs = |crossing: bool, answers: [Result<u8>; 2]| {
        let mut answers = answers.into_iter();
        let mut ran = 0;
        let answer = settling_crossings(|| {
            ran += 1;
            if crossing && ran == 1 {
                CONTACTS.with(|c| c.borrow().crossings().note());
            }
            answers.next().unwrap()
        });
        (answer, ran)
    };
    let refused = || Err(Error::Empty);
    assert!(matches!(runs(true, [refused(), Ok(2)]), (Ok(2), 2)));
    assert!(matches!(
        runs(true, [refused(), Err(Error::Argument)]),
        (Err(Error::Argument), 2)
    ));
    assert!(matches!(
        runs(true, [refused(), Err(Error::Cancelled)]),
        (Err(Error::Cancelled), 2)
    ));
    assert!(matches!(runs(true, [Ok(1), Ok(2)]), (Ok(1), 1)));
    assert!(matches!(
        runs(true, [Err(Error::Cancelled), Ok(2)]),
        (Err(Error::Cancelled), 1)
    ));
    assert!(matches!(
        runs(false, [refused(), Ok(2)]),
        (Err(Error::Empty), 1)
    ));
}

/// #38047, review: with a crossing added to where a wall and a plane meet, the answer without it is
/// taken where it is not wrong at a dip deeper than 30 tolerances, and else the one with it. Where
/// both are wrong the refusal is as before, and where nothing tells whether an answer is wrong the
/// one with it is taken.
#[test]
fn an_answer_without_a_walls_added_crossing_comes_first() {
    use solidcore::kernel::Dip;
    let note = |ran: u8, tolerances: f64| {
        CONTACTS.with(|c| {
            let c = c.borrow();
            if ran == 1 {
                c.crossings().note_wall();
                c.crossings().note_dips(&[Dip {
                    at: [0.0; 3],
                    middle: [0.0; 3],
                    tolerances,
                }]);
            }
        });
    };
    let run = |tolerances: f64, wrong: &[u8], refused: &[u8]| {
        let mut ran = 0_u8;
        settling_contacts_held(
            || {
                ran += 1;
                note(ran, tolerances);
                ran
            },
            |r| !refused.contains(r),
            |r, dips| (!dips.is_empty() && wrong.contains(r)).then_some(100 + r),
            |r, _| !wrong.contains(r),
        )
    };
    assert_eq!(run(5000.0, &[], &[]), 2);
    assert_eq!(run(5000.0, &[2], &[]), 1);
    assert_eq!(run(50.0, &[2], &[]), 1);
    assert_eq!(run(20.0, &[2], &[]), 2);
    assert_eq!(run(5000.0, &[], &[2]), 1);
    assert_eq!(run(5000.0, &[], &[1]), 2);
    assert_eq!(run(5000.0, &[1, 2], &[]), 102);
    let mut ran = 0_u8;
    let plain = settling_contacts(
        || {
            ran += 1;
            note(ran, 5000.0);
            ran
        },
        |_| true,
    );
    assert_eq!(plain, 1);
}

/// #36862: an answer that stands but is wrong at a dip beside an added crossing is made again
/// without, and refused where that one is wrong at a dip far from thin. A dip within 100 tolerances
/// is held against neither.
#[test]
fn an_answer_wrong_at_a_dip_is_made_again_without_the_crossing() {
    use solidcore::kernel::Dip;
    let run = |tolerances: f64, wrong: &[u8]| {
        let mut ran = 0_u8;
        settling_contacts_held(
            || {
                ran += 1;
                CONTACTS.with(|c| {
                    let c = c.borrow();
                    if ran == 1 {
                        c.crossings().note();
                        c.crossings().note_dips(&[Dip {
                            at: [0.0; 3],
                            middle: [0.0; 3],
                            tolerances,
                        }]);
                    }
                });
                ran
            },
            |_| true,
            |r, dips| (!dips.is_empty() && wrong.contains(r)).then_some(100 + r),
            |r, _| !wrong.contains(r),
        )
    };
    assert_eq!(run(5000.0, &[]), 1);
    assert_eq!(run(5000.0, &[1]), 2);
    assert_eq!(run(5000.0, &[1, 2]), 102);
    assert_eq!(run(500.0, &[1, 2]), 2);
    assert_eq!(run(50.0, &[1, 2]), 1);
    // a second try holds the answer without the crossing as strictly as the one with it
    let own = set_thread_second_try(true);
    assert_eq!(run(5000.0, &[1, 2]), 102);
    assert_eq!(run(500.0, &[1, 2]), 102);
    assert_eq!(run(500.0, &[1]), 2);
    assert_eq!(run(50.0, &[1, 2]), 1);
    // and against the dips of a curve that no crossing was added to
    let answer = settling_contacts_held(
        || {
            CONTACTS.with(|c| {
                c.borrow().crossings().note_dips(&[Dip {
                    at: [0.0; 3],
                    middle: [0.0; 3],
                    tolerances: 500.0,
                }]);
            });
            1_u8
        },
        |_| true,
        |r, dips| (!dips.is_empty()).then_some(100 + r),
        |_, _| false,
    );
    assert_eq!(answer, 101);
    set_thread_second_try(own);
}

/// #41551: where a thin crossing was withheld, an answer that does not stand or is wrong at a dip of
/// that curve is made again with it. That answer is taken only where it is right at the dips too, and
/// else the first is, or its refusal where the dip it lost is far from thin.
#[test]
fn an_answer_wrong_at_a_dip_is_made_again_with_the_thin_crossing() {
    use solidcore::kernel::Dip;
    let doubted = Cell::new(0_u8);
    let run = |tolerances: f64, falls: &[u8], wrong: &[u8]| {
        let mut ran = 0_u8;
        settling_contacts_held(
            || {
                ran += 1;
                CONTACTS.with(|c| {
                    if ran == 1 {
                        c.borrow().crossings().note_withheld(&[Dip {
                            at: [0.0; 3],
                            middle: [0.0; 3],
                            tolerances,
                        }]);
                    }
                });
                ran
            },
            |r| !falls.contains(r),
            |r, dips| (!dips.is_empty() && wrong.contains(r)).then_some(100 + r),
            |r, _| !wrong.contains(r) && *r != doubted.get(),
        )
    };
    assert_eq!(run(500.0, &[], &[]), 1);
    assert_eq!(run(50.0, &[], &[1]), 1);
    assert_eq!(run(500.0, &[], &[1]), 2);
    assert_eq!(run(50.0, &[1], &[]), 2);
    // (a third time with the touches of a curve taken for on the plane)
    assert_eq!(run(50.0, &[1], &[2]), 3);
    assert_eq!(run(500.0, &[2], &[1]), 3);
    assert_eq!(run(500.0, &[], &[1, 2]), 3);
    assert_eq!(run(50.0, &[1, 3], &[2]), 1);
    assert_eq!(run(500.0, &[], &[1, 2, 3]), 1);
    assert_eq!(run(5000.0, &[], &[1, 2, 3]), 101);
    // an answer with a dip in doubt takes the place of a wrong one, never of a refusal
    doubted.set(2);
    assert_eq!(run(500.0, &[], &[1]), 2);
    assert_eq!(run(500.0, &[1], &[]), 3);
    doubted.set(3);
    assert_eq!(run(500.0, &[1, 2], &[]), 1);
}

/// #35484: work tried again because the body check refused it does not settle for the answer
/// without the added crossings, which nothing holds against the dips here: its refusal stands.
#[test]
fn a_second_try_does_not_leave_the_crossings_out() {
    let mut ran = 0;
    let mut attempt = || {
        ran += 1;
        if ran % 2 == 1 {
            CONTACTS.with(|c| c.borrow().crossings().note());
            return Err(Error::Empty);
        }
        Ok(ran)
    };
    assert!(matches!(
        settling_contacts(&mut attempt, Result::is_ok),
        Ok(2)
    ));
    assert!(matches!(settling_crossings(&mut attempt), Ok(4)));
    let own = set_thread_second_try(true);
    let contacts = settling_contacts(&mut attempt, Result::is_ok);
    ran = 0;
    let crossings = settling_crossings(|| -> Result<u8> {
        ran += 1;
        CONTACTS.with(|c| c.borrow().crossings().note());
        Err(Error::Empty)
    });
    set_thread_second_try(own);
    assert!(matches!(contacts, Err(Error::Empty)));
    assert!(matches!(crossings, Err(Error::Empty)));
    assert_eq!(ran, 1);
}

/// solidcraft#29806: an operation that fails after a short line was taken as running along its
/// edge runs again with such lines crossing, and that answer is taken where it stands; one that
/// stands, or fails without such a line, runs once.
#[test]
fn an_operation_with_a_short_line_in_doubt_is_tried_with_it_crossing() {
    let run = |doubt: bool, stands: [bool; 2]| {
        let mut ran = 0_usize;
        let made = settling_short_lines(
            || {
                ran += 1;
                CONTACTS.with(|c| {
                    let c = c.borrow();
                    assert_eq!(c.crosses_short_lines(), ran == 2);
                    if doubt {
                        c.note_short_line();
                    }
                });
                ran
            },
            |&r| stands[r - 1],
        );
        (made, ran)
    };
    assert_eq!(run(true, [false, true]), (2, 2));
    assert_eq!(run(true, [false, false]), (1, 2));
    assert_eq!(run(true, [true, true]), (1, 1));
    assert_eq!(run(false, [false, true]), (1, 1));
}

/// solidcraft#29806: an answer that stands but keeps apart what the short line would join is given
/// up only for one that stands and joins.
#[test]
fn an_answer_that_joins_nothing_is_tried_with_the_short_line_crossing() {
    let run = |stands: [bool; 2], joins: [bool; 2]| {
        let mut ran = 0_usize;
        settling_short_lines_that_join(
            || {
                ran += 1;
                CONTACTS.with(|c| c.borrow().note_short_line());
                ran
            },
            |&r| stands[r - 1],
            |&r| joins[r - 1],
        )
    };
    assert_eq!(run([true, true], [false, true]), 2);
    assert_eq!(run([true, true], [false, false]), 1);
    assert_eq!(run([true, false], [false, true]), 1);
    assert_eq!(run([true, true], [true, true]), 1);
    assert_eq!(run([false, true], [false, false]), 2);
}

/// An operation refused after planes of far faces were counted runs once more with them left out.
/// The second answer is taken only where it stands, and nothing runs twice where the first stands,
/// where no such planes were met, or inside an operation that leaves them out already.
#[test]
fn a_refusal_with_far_planes_counted_is_tried_again_leaving_them_out() {
    let run = |meets: bool, answers: [i32; 2]| {
        let mut left_out = Vec::new();
        let answer = settling_far_planes(
            || {
                // (readings made anew for an attempt keep what is left out)
                settling_contacts(
                    || {
                        CONTACTS.with(|c| {
                            let c = c.borrow();
                            let planes = c.far_planes();
                            if meets {
                                planes.note_met();
                            }
                            left_out.push(planes.left_out());
                            answers[usize::from(planes.left_out())]
                        })
                    },
                    |_| true,
                )
            },
            |r| *r > 0,
        );
        (answer, left_out)
    };
    assert_eq!(run(true, [-1, 2]), (2, vec![false, true]));
    assert_eq!(run(true, [-1, -2]), (-1, vec![false, true]));
    assert_eq!(run(true, [1, 2]), (1, vec![false]));
    assert_eq!(run(false, [-1, 2]), (-1, vec![false]));
    let leaving_out = ContactReadings::default().with_far_planes(&FarPlanes::leaving_out());
    let inside = with_readings(leaving_out, || run(true, [-1, -2]));
    assert_eq!(inside, (-2, vec![true]));
}

/// #27209 with #36862: a cut whose edge is split at a vertex the tolerance off it, in an operation
/// that also added a crossing and whose answer is wrong at a dip beside it. Made again without the
/// crossing it is as wrong, for the split is still there, and that refusal is to lead to the cut
/// without the split. Held against the dip alone the operation is refused, and with the splits
/// alone the wrong body is kept.
///
/// The cut is a real one, of a pocket whose wall stops 0.00002 short of a block's side; the
/// crossing and its dip are noted by the test, the pocket having no curved side, and the full check
/// tells the wrong body. The wall is turned by 2.6 millionths of a radian, and the block runs on to
/// x = -4, so that inside the block's box its plane comes within the tolerance of the side's
/// (0.00002 - 4.45 · 0.0000026 = 0.0000084 at x = -4): in a block from x = 0 the two would stay
/// apart, the tolerance would be tightened to tell them apart, and the first cut would be right
/// (#32094). The block has 8.5 · 6 · 2.8 = 142.8. The pocket is 3.375 - 0.45 = 2.925 long,
/// (5.99998 + 5.999972395) / 2 - 1.8 = 4.1999761975 wide on average and 2.8 - 1.12 = 1.68 deep:
/// 20.638683035. That leaves 122.161316965.
#[test]
fn a_cut_wrong_at_a_dip_with_and_without_the_crossing_is_made_without_the_split() {
    use crate::boolean::boolean;
    use crate::sweep::{extrude, Curve, DraftCorner};
    use crate::{BooleanOp, CheckLevel};
    use solidcore::kernel::Dip;
    all_fixes();
    // a prism as the app makes it: a profile extruded from its foot, read back
    let made = |profile: [[f64; 2]; 4], z: f64, top: f64| {
        let p = profile.map(|[x, y]| [x, y, z]);
        let lines: Vec<Curve> = (0..4)
            .map(|i| Curve::Line {
                start: p[i],
                end: p[(i + 1) % 4],
            })
            .collect();
        let up = [0.0, 0.0, 1.0];
        let body = extrude(&lines, up, top - z, 0.0, DraftCorner::Curvature, true).unwrap();
        let (record, _) = body.to_record().unwrap();
        Body::from_record(&record, true).unwrap().0
    };
    let valid = |cut: &Body| {
        let (record, _) = cut.to_record().unwrap();
        let read = Body::from_record(&record, true).unwrap().0;
        read.check(CheckLevel::All).unwrap().is_valid()
    };
    // for each run, whether an edge is split only strictly within the tolerance
    let runs = std::cell::RefCell::new(Vec::new());
    let cut = || {
        CONTACTS.with(|c| {
            let c = c.borrow();
            let mut runs = runs.borrow_mut();
            runs.push(c.is_strict());
            // (the second run is the one with crossings left out)
            if runs.len() != 2 {
                c.crossings().note();
                c.crossings().note_dips(&[Dip {
                    at: [0.0; 3],
                    middle: [0.0; 3],
                    tolerances: 5000.0,
                }]);
            }
        });
        certifying(false, || {
            let block = made([[-4.0, 0.0], [4.5, 0.0], [4.5, 6.0], [-4.0, 6.0]], 0.0, 2.8);
            let wall = [[3.375, 5.999972395], [0.45, 5.99998]];
            let pocket = made([[0.45, 1.8], [3.375, 1.8], wall[0], wall[1]], 1.12, 2.8);
            boolean(block, pocket, BooleanOp::Subtract)
        })
    };
    let wrong = |r: &Result<Option<Body>>, dips: &[[f64; 3]]| {
        let body = r.as_ref().ok()?.as_ref()?;
        (!dips.is_empty() && !valid(body)).then_some(Err(Error::Empty))
    };

    let body = settling_splits_held(cut, Result::is_ok, |_| true, wrong, |_, _| false)
        .unwrap()
        .unwrap();
    assert_eq!(runs.take(), [false, false, true]);
    assert!(valid(&body));
    let got = body.volume(1e-8).unwrap();
    assert!((got - 122.161_316_965_485).abs() < 1e-10, "{got}");

    let held = settling_contacts_held(cut, Result::is_ok, wrong, |_, _| false);
    assert!(matches!(held, Err(Error::Empty)));
    assert_eq!(runs.take(), [false, false]);

    let split = settling_splits(cut, Result::is_ok, |_| true);
    assert!(!valid(&split.unwrap().unwrap()));
    assert_eq!(runs.take(), [false]);
}

/// tangency-labs/solidcraft#40612: two flat faces along a thin strip are taken as one patch only where
/// no answer before stands, and after the tries without the splits at the tolerance and with a flat
/// face and a cylinder's apart; not in a later try, nor in the one with a vertex for two crossings.
///
/// Each attempt does real operations, which leave the three doubts: two walls, one with a
/// corner 1.5e-5 inside the other's side (#40612), a pocket whose wall stops 0.00002 short of a
/// block's side (#27209) and a box whose side stops 3e-7 inside a bore (#41541). Its answer is the
/// test's: which try it was, told from the readings.
#[test]
#[allow(clippy::disallowed_methods)] // places the test's own tube, not ops geometry
fn a_thin_strip_is_one_patch_only_where_no_try_before_stands() {
    use crate::boolean::boolean;
    use crate::prism::extrude_planar_regions;
    use crate::sweep::{revolve, Curve};
    use crate::BooleanOp;
    use solidcore_record::{Loop2, Plane, Region2, Vec2};
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Try {
        First,
        Unsplit,
        Apart,
        OnePatch,
    }
    use Try::{Apart, First, OnePatch, Unsplit};
    all_fixes();
    let prism = |outline: [[f64; 2]; 4], from: f64, to: f64| {
        let region = Region2 {
            outer: Loop2::polygon(&outline.map(|[x, y]| Vec2 { x, y })),
            holes: vec![],
        };
        extrude_planar_regions(&Plane::XY, &[region], from, to).unwrap()
    };
    let rectangle =
        |[x0, x1]: [f64; 2], [y0, y1]: [f64; 2]| [[x0, y0], [x1, y0], [x1, y1], [x0, y1]];
    let below = prism(rectangle([-50.0, 50.0], [-4.0, 0.0]), 0.0, 40.0);
    let above = [[0.0, -1.5e-5], [4.0, 0.0], [4.0, 60.0], [0.0, 60.0]];
    let above = prism(above, 0.0, 40.0);
    // (the block runs on to x = -4, where the pocket's turned wall comes within the tolerance of
    // its side, as in `a_cut_wrong_at_a_dip_with_and_without_the_crossing_is_made_without_the_split`)
    let block = prism(rectangle([-4.0, 4.5], [0.0, 6.0]), 0.0, 2.8);
    let pocket = [
        [0.45, 1.8],
        [3.375, 1.8],
        [3.375, 5.999_972_395],
        [0.45, 5.999_98],
    ];
    let pocket = prism(pocket, 1.12, 2.8);
    // (the tube's seam a hair beside the line the box's side is nearest along)
    let (sn, cs) = solidcore::math::det::sin_cos(0.001_42);
    let on = |r: f64, z: f64| [-r * sn, r * cs, z];
    let ring = [
        on(25.689, 0.0),
        on(31.067, 0.0),
        on(31.067, 67.123),
        on(25.689, 67.123),
    ];
    let ring: Vec<Curve> = (0..4)
        .map(|i| Curve::Line {
            start: ring[i],
            end: ring[(i + 1) % 4],
        })
        .collect();
    let full = std::f64::consts::TAU;
    let tube = revolve(&ring, [0.0; 3], [0.0, 0.0, 1.0], full, true).unwrap();
    let bar = rectangle([-11.532, 13.161], [21.71, 25.689 - 3.04e-7]);
    let bar = prism(bar, 24.978, 40.613);

    let tries = |stands_by: Option<Try>| {
        let mut ran = Vec::new();
        let answer = settling_splits(
            || {
                for (a, b, op) in [
                    (&below, &above, BooleanOp::Union),
                    (&block, &pocket, BooleanOp::Subtract),
                    (&tube, &bar, BooleanOp::Union),
                    (&tube, &bar, BooleanOp::Subtract),
                ] {
                    let _ = boolean(a.copy().unwrap(), b.copy().unwrap(), op);
                }
                let made = CONTACTS.with(|c| {
                    let c = c.borrow();
                    let shown = format!("{c:?}");
                    let on = |reading: &str| shown.contains(&format!("{reading}: true"));
                    match (c.is_strict(), on("all_over"), on("one_patch")) {
                        (false, false, false) => First,
                        (true, false, false) => Unsplit,
                        (false, true, false) => Apart,
                        (false, false, true) => OnePatch,
                        other => panic!("no such try: {other:?}"),
                    }
                });
                // (each is done by more than one reading of the contacts)
                if ran.last() != Some(&made) {
                    ran.push(made);
                }
                made
            },
            |made| Some(*made) == stands_by,
            |_| true,
        );
        (answer, ran)
    };
    assert_eq!(tries(Some(First)), (First, vec![First]));
    assert_eq!(tries(Some(Unsplit)), (Unsplit, vec![First, Unsplit]));
    assert_eq!(tries(Some(Apart)), (Apart, vec![First, Unsplit, Apart]));
    let every = vec![First, Unsplit, Apart, OnePatch];
    assert_eq!(tries(Some(OnePatch)), (OnePatch, every.clone()));
    assert_eq!(tries(None), (First, every));
    let later = trying_again(|| tries(Some(OnePatch)));
    assert_eq!(later, (First, vec![First, Unsplit]));
    let shared = holding_grazes(Grazes::shared(), || tries(Some(OnePatch)));
    assert_eq!(shared, (First, vec![First, Unsplit, Apart]));
}

/// tangency-labs/solidcraft#43110: a strip of two flat faces that lacks an edge is given it only
/// where no answer before stands, so what another try builds stays as it was; not in a later try,
/// nor in the one with a vertex for two crossings.
///
/// Each attempt joins two boxes that share a side, one turned by 0.2 degrees about the middle line
/// of that side: their bottoms cross in a strip whose edges lie 1.2e-5 off the other bottom. Its
/// answer is the test's: whether the strip gets its edges, told from the readings.
#[test]
#[allow(clippy::disallowed_methods)] // places the test's own box, not ops geometry
fn a_strip_gets_its_missing_edges_only_where_no_try_before_stands() {
    use crate::boolean::boolean;
    use crate::BooleanOp;
    all_fixes();
    let (s, c) = solidcore::math::det::sin_cos(0.2_f64.to_radians());
    let a = make_box([-50.0, 0.0, -2.0], [50.0, 60.0, 4.0]).unwrap();
    let b = make_box([0.0, 0.0, -2.0], [50.0, 60.0, 4.0]).unwrap();
    b.transform(&[
        [c, 0.0, -s, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [s, 0.0, c, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ])
    .unwrap();
    let tries = |stands_at_first: bool| {
        let mut ran = Vec::new();
        let answer = settling_splits(
            || {
                let _ = boolean(a.copy().unwrap(), b.copy().unwrap(), BooleanOp::Union);
                let edged = CONTACTS.with(|c| format!("{:?}", c.borrow()));
                let edged = edged.contains("strip_edges: true");
                // (each is done by more than one reading of the contacts)
                if ran.last() != Some(&edged) {
                    ran.push(edged);
                }
                edged
            },
            |&edged| edged || stands_at_first,
            |_| true,
        );
        (answer, ran)
    };
    assert_eq!(tries(true), (false, vec![false]));
    assert_eq!(tries(false), (true, vec![false, true]));
    assert_eq!(trying_again(|| tries(false)), (false, vec![false]));
    let shared = holding_grazes(Grazes::shared(), || tries(false));
    assert_eq!(shared, (false, vec![false]));
}

/// Where no answer stands, a ball is read three more ways, each once: a point beside a pole is
/// taken as on it there from the start, and is not first tried as off it again.
#[test]
fn the_other_readings_of_a_ball_do_not_try_its_poles_twice() {
    let tried = std::cell::RefCell::new(Vec::new());
    let refused = settling_latitudes(
        || {
            settling_poles(
                || {
                    let poles = CONTACTS.with(|c| c.borrow().poles().reading());
                    tried.borrow_mut().push((ball_reading(), poles));
                    // (so that every reading runs)
                    CONTACTS.with(|c| c.borrow().kept_short().note());
                    false
                },
                |&built| built,
            )
        },
        |&built| built,
    );
    assert!(!refused);
    let later = BallReading::OTHERS.map(|b| (b, PoleReading::ByDerivatives));
    let first = (BallReading::USUAL, PoleReading::ByDistance);
    assert_eq!(tried.take(), [&[first], &later[..]].concat());
    assert!(!TRYING_AGAIN.with(Cell::get));
}

/// tangency-labs/solidcraft#40550: a refused operation on balls is done again with faces that may
/// reach a pole only by a latitude with which some face was kept short of one: by the other it
/// would do the same again. An answer that stands ends it, and one inside another tells it.
#[test]
fn balls_are_not_read_again_where_that_changes_nothing() {
    let usual = BallReading::USUAL;
    let [axis, poles, both] = BallReading::OTHERS;
    // which latitudes keep a face short, and what runs then
    for (short, stands_by, ran) in [
        (vec![], None, vec![usual, axis]),
        (vec![usual], None, vec![usual, axis, poles]),
        (vec![axis], None, vec![usual, axis, both]),
        (vec![usual, axis], None, vec![usual, axis, poles, both]),
        (vec![usual, axis], Some(poles), vec![usual, axis, poles]),
        (vec![usual], Some(usual), vec![usual]),
    ] {
        let runs = std::cell::RefCell::new(Vec::new());
        let attempt = || {
            let reading = ball_reading();
            runs.borrow_mut().push(reading);
            if short.contains(&reading) {
                CONTACTS.with(|c| c.borrow().kept_short().note());
            }
            Some(reading) == stands_by
        };
        let own = KeptShort::default();
        let readings = ContactReadings::default().with_kept_short(own.clone());
        let stood = with_readings(readings, || settling_latitudes(attempt, |r| *r));
        assert_eq!(runs.take(), ran, "{short:?}");
        assert_eq!(stood, stands_by.is_some());
        assert_eq!(own.any(), !short.is_empty());
    }
}

/// solidcraft#41868: that a march turned aside where two branches meet is told, from this thread and
/// from the ones it works on, whatever else is settled inside, and so is the second try's going on
/// there. Nothing in that is noted for a third.
#[test]
fn a_march_turned_aside_at_a_meeting_is_told_and_the_second_try_steps_over_it() {
    let meetings = || CONTACTS.with(|c| c.borrow().meetings().clone());
    let seen = || {
        settling_node_ends(
            || map_parallel(vec![(); 4], |()| Ok(meetings().are_stepped_over())).unwrap(),
            |_| true,
        )
    };
    let own = Meetings::default();
    let outer = ContactReadings::default().with_meetings(own.clone());
    with_readings(outer, || {
        assert_eq!(noting_meetings(seen), (vec![false; 4], false));
        assert!(!own.turned_aside());
        let noted = || {
            settling_node_ends(
                || {
                    map_parallel(vec![(); 4], |()| {
                        meetings().note_turned_aside();
                        Ok(1)
                    })
                    .unwrap()
                    .len()
                },
                |_| true,
            )
        };
        assert_eq!(noting_meetings(noted), (4, true));
        assert!(own.turned_aside(), "the attempt around it is told too");
        stepping_over_meetings(|| {
            assert!(later_try(), "no other later try inside the second");
            assert_eq!(noting_meetings(seen), (vec![true; 4], false));
            assert_eq!(noting_meetings(noted), (4, false));
        });
        assert!(!meetings().are_stepped_over() && !later_try());
    });
}

/// A kernel that has already numbered `bodies` B-reps.
fn having_numbered(bodies: u64) -> Kernel {
    let mut k = fresh();
    for _ in 0..bodies {
        solidcore::topology::brep::p3::notify_serial(&mut k.context, &mut Brep::new()).unwrap();
    }
    k
}

/// `work` with `k` the one idle kernel, so its first call runs on `k`.
fn on_kernel<T>(k: Kernel, work: impl FnOnce() -> T) -> T {
    *IDLE.lock().unwrap() = vec![k];
    work()
}

/// A blend comes out the same whichever kernels ran the calls before it and how many bodies
/// each has numbered (tangency-labs/solidcraft#41204). A plate with two edges rounded, mirrored
/// in place on one kernel, keeps the names that kernel gave its faces; the blend of the upright
/// edge between the rounds then runs on another. Where that one gave its own working body the
/// number the plate had, a name meant a face of each and the blend was refused.
#[test]
fn a_blend_is_the_same_whatever_its_kernel_has_numbered() {
    in_own_process(
        "session::tests::a_blend_is_the_same_whatever_its_kernel_has_numbered",
        || {
            use crate::{blend, Blend, Corners};
            all_fixes();
            let mirror = [
                [-1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ];
            let edge_at = crate::ball_corner_tests::edge_at;
            let plate = |k: Kernel| {
                let b = make_box([0.0; 3], [40.0, 30.0, 10.0]).unwrap();
                let rounded = [[0.0, 15.0, 10.0], [20.0, 30.0, 0.0]].map(|p| edge_at(&b, p));
                blend(&b, Blend::Round, &rounded, &[1.25; 2], &[], Corners::Filled).unwrap();
                on_kernel(k, || b.transform(&mirror)).unwrap();
                b
            };
            for kind in [Blend::Round, Blend::Chamfer] {
                let mut volume = None;
                let mut check = |before: u64, then: u64, alone: bool| {
                    let what = format!("{kind:?}: {before}, then {then}, workers held: {alone}");
                    let b = plate(having_numbered(before));
                    let upright = edge_at(&b, [0.0, 30.0, 5.0]);
                    let blended = || blend(&b, kind, &[upright], &[1.5], &[], Corners::Filled);
                    let made = on_kernel(having_numbered(then), || {
                        if alone {
                            solidcore::among_workers(blended)
                        } else {
                            blended()
                        }
                    });
                    assert!(made.is_ok(), "{what}: {made:?}");
                    let v = b.volume(1e-12).unwrap();
                    assert_eq!(*volume.get_or_insert(v), v, "{what}");
                };
                for then in 0..14 {
                    for before in [0, 1, 2, 5, 9] {
                        // with the kernel's workers free, and held by another call: this one
                        // then works everything out itself
                        check(before, then, false);
                        check(before, then, true);
                    }
                }
            }
        },
    );
}

/// #37299: an operation that is refused with an edge's two crossings of a face kept apart, or whose
/// answer is disproved, is done once more with one vertex for both, on this thread and on the ones it
/// works on. The first answer is given where none were kept apart, where it stands and is not
/// disproved, and where it is refused and the second does not stand or does not hold; the refusal of
/// a disproved one (9) in its place.
#[test]
fn a_refusal_with_crossings_kept_apart_is_tried_with_one_vertex_for_both() {
    let run = |kept: bool, good: &[u8], wrong: bool, holds: bool| {
        let mut ran = 0_u8;
        let answer = settling_grazes(
            || {
                ran += 1;
                let seen = map_parallel(vec![(); 4], |()| Ok(grazes().are_shared())).unwrap();
                assert_eq!(seen, [ran == 2; 4]);
                assert!(
                    ran == 1 || later_try(),
                    "no other later try inside the second"
                );
                if kept {
                    grazes().note_kept_apart();
                }
                ran
            },
            |r| good.contains(r),
            |r| {
                assert!(kept && *r == 1, "only a first answer with two kept apart");
                wrong.then_some(9)
            },
            |r| {
                assert_eq!(*r, 2, "only the second answer is asked");
                holds
            },
        );
        assert!(!grazes().are_shared());
        (answer, ran)
    };
    assert_eq!(run(true, &[2], false, true), (2, 2));
    assert_eq!(run(true, &[2], false, false), (1, 2));
    assert_eq!(run(true, &[], false, true), (1, 2));
    assert_eq!(run(true, &[1, 2], false, true), (1, 1));
    assert_eq!(run(false, &[2], false, true), (1, 1));
    assert_eq!(run(true, &[1, 2], true, true), (2, 2));
    assert_eq!(run(true, &[1, 2], true, false), (9, 2));
    assert_eq!(run(true, &[1], true, true), (9, 2));
    assert_eq!(run(false, &[1, 2], true, true), (1, 1));
    assert_eq!(trying_again(|| run(true, &[2], false, true)), (1, 1));
}

/// A ball met again turned about its centre (tangency-labs/solidcraft#32271) is the same ball
/// with its poles elsewhere: what is left of it on one side of a plane half its radius from its
/// centre is a cap of 5 pi r^3 / 24, or the ball less that, however it is turned, and its
/// surface keeps its centre and radius. An answer that stands is not made again, one that never
/// does comes back as it first was, and only a body that is one whole ball is turned.
#[test]
fn a_whole_ball_is_turned_only_where_the_first_answer_does_not_stand() {
    use crate::body::make_sphere;
    use crate::boolean::{boolean, turned_ball};
    use crate::{BooleanOp, CheckLevel};
    use solidcore_record::brep::Surface;
    let (centre, r) = ([1000.0, -2000.0, 500.0], 10.0);
    let axes = |b: &Body| -> Vec<[[f64; 3]; 3]> {
        let (record, _) = b.to_record().unwrap();
        let ball = |f: &solidcore_record::brep::Face| match &f.surface {
            Surface::Sphere { frame, radius } => {
                assert!((radius - r).abs() < 1e-12, "{radius}");
                Some([frame.origin, frame.x_axis, frame.y_axis])
            }
            _ => None,
        };
        record.faces.iter().filter_map(ball).collect()
    };
    // the ball less the half space above z = 505, or that part of it
    let met = |ball: &Body, op: BooleanOp| {
        let block = make_box([980.0, -2020.0, 505.0], [40.0, 40.0, 40.0]).unwrap();
        boolean(ball.copy().unwrap(), block, op).unwrap().unwrap()
    };
    let turns = std::cell::RefCell::new(Vec::new());
    let whole = make_sphere(centre, r).unwrap();
    let cap = 5.0 * std::f64::consts::PI * r * r * r / 24.0;
    let all = 32.0 * cap / 5.0;
    let tried = |ball: &Body, op: BooleanOp, stands_at: usize| {
        turns.take();
        let attempt = |turn: Option<BallTurn>| {
            turns.borrow_mut().push(turn);
            match turn {
                Some(turn) => met(&turned_ball(ball, turn).unwrap().unwrap(), op),
                None => met(ball, op),
            }
        };
        let first = attempt(None);
        settling_turned_balls(
            first,
            |turn| attempt(Some(turn)),
            |_| turns.borrow().len() >= stands_at,
        )
    };
    let (first, second) = (Some(BallTurn::First), Some(BallTurn::Second));
    for (op, want) in [
        (BooleanOp::Intersect, cap),
        (BooleanOp::Subtract, all - cap),
    ] {
        let mut poles = Vec::new();
        for (stands_at, runs) in [
            (1, vec![None]),
            (2, vec![None, first]),
            (3, vec![None, first, second]),
        ] {
            let made = tried(&whole, op, stands_at);
            assert_eq!(turns.take(), runs);
            assert!(made.check(CheckLevel::All).unwrap().is_valid());
            let got = made.volume(1e-9).unwrap();
            assert!((got - want).abs() < 1e-9 * want, "{got} for {want}");
            let [[origin, x, y]] = axes(&made)[..] else {
                panic!("one spherical face");
            };
            assert!(
                (0..3).all(|i| (origin[i] - centre[i]).abs() < 1e-9),
                "{origin:?}"
            );
            poles.push([0, 1, 2].map(|i| {
                let (j, k) = ((i + 1) % 3, (i + 2) % 3);
                x[j] * y[k] - x[k] * y[j]
            }));
        }
        for (got, want) in poles.iter().zip([
            [0.0, 0.0, 1.0],
            [-2.0 / 3.0, -1.0 / 3.0, 2.0 / 3.0],
            [11.0 / 15.0, 2.0 / 15.0, 10.0 / 15.0],
        ]) {
            assert!(
                (0..3).all(|i| (got[i] - want[i]).abs() < 1e-12),
                "{got:?} for {want:?}"
            );
        }
        // no turn stands: the first answer, its poles where they were
        let made = tried(&whole, op, 9);
        assert_eq!(turns.take(), [None, first, second]);
        assert_eq!(axes(&made), axes(&whole));
    }
    // the turned ball is the same body: its size, place and record order are the ball's
    let turned = turned_ball(&whole, BallTurn::First).unwrap().unwrap();
    assert_eq!(turned.counts().unwrap(), whole.counts().unwrap());
    let got = turned.volume(1e-9).unwrap();
    assert!((got - all).abs() < 1e-9 * all, "{got} for {all}");
    // a ball already cut is not turned, nor a body that is no ball
    let dome = met(&whole, BooleanOp::Subtract);
    assert!(turned_ball(&dome, BallTurn::First).unwrap().is_none());
    let block = make_box([0.0; 3], [1.0; 3]).unwrap();
    assert!(turned_ball(&block, BallTurn::First).unwrap().is_none());
}

/// The tries with a ball turned are later tries: the second tries of [`settling_poles`] and
/// [`settling_splits`], which only an operation's first is given, do not start again inside them.
#[test]
fn a_try_with_a_ball_turned_starts_no_second_try_for_poles_or_splits() {
    let again = || TRYING_AGAIN.with(Cell::get);
    let mut later = Vec::new();
    let stands = |made: &bool| *made;
    assert!(!settling_turned_balls(
        false,
        |turn| {
            later.push((turn, again()));
            false
        },
        stands
    ));
    assert_eq!(later, BallTurn::ALL.map(|turn| (turn, true)));
    assert!(!again());
}

/// tangency-labs/solidcraft#21194: the try with a sunk cylinder told apart from its flat face comes
/// only after an answer that does not stand, once, and as a later try. A line in doubt starts no try
/// of its own in it. It is not made inside a later try, and its answer counts only where it stands.
#[test]
fn a_sunk_cylinder_is_told_apart_once_and_starts_no_other_try() {
    let apart = || SUNK_APART.with(Cell::get);
    let run = |first: usize, stands_at: usize| {
        let mut ran = 0_usize;
        let made = settling_sunk_cylinders(
            first,
            || {
                settling_short_lines(
                    || {
                        ran += 1;
                        assert!(apart() && later_try());
                        CONTACTS.with(|c| c.borrow().note_short_line());
                        ran
                    },
                    |_| false,
                )
            },
            |&made| made == stands_at,
        );
        (made, ran)
    };
    assert_eq!(run(0, 0), (0, 0));
    assert_eq!(run(0, 1), (1, 1));
    assert_eq!(run(0, 2), (0, 1));
    assert_eq!(trying_again(|| run(0, 1)), (0, 0));
    assert!(!apart() && !later_try());
}

/// What the call of the judge in the test below holds: a judge is a plain function, which can only
/// leave it here.
static JUDGE_HOLDS: AtomicUsize = AtomicUsize::new(0);

/// Work on memos of its own ([`with_memos_of_its_own`]) has them on the kernel of each call, on
/// its workers', on the threads it shares its items with and on the thread that judges a blend
/// ([`crate::body::FinishJudge`]), where the application named memos for every kernel. After it,
/// also after an error and a panic, this thread's calls are on the application's again, and no
/// kernel waiting for a call holds any other.
#[test]
fn work_on_memos_of_its_own_leaves_the_applications_to_every_other_call() {
    in_own_process(
        "session::tests::work_on_memos_of_its_own_leaves_the_applications_to_every_other_call",
        || {
            all_fixes();
            let named = SharedMemos::default();
            set_shared_memos(named.clone());
            let held = |k: &Kernel| Arc::as_ptr(&k.certificates) as usize;
            let mut app = Kernel::new(&KernelOptions::default());
            app.share_memos(&named);
            let app = held(&app);
            let call = || run("holds", |k| Ok(held(k))).unwrap();
            let workers = || {
                run("workers", |k| {
                    run_parallel(k, (0..64).collect(), |wk, _: i32| Ok(held(wk)))
                })
                .unwrap()
            };
            let threads = || map_parallel((0..64).collect(), |_: i32| Ok(call())).unwrap();
            let judge = || {
                let judged = |_: Body| {
                    let held = run("judge", |k| Ok(Arc::as_ptr(&k.certificates) as usize)).ok()?;
                    JUDGE_HOLDS.store(held, Ordering::SeqCst);
                    Some(true)
                };
                let body = make_box([0.0; 3], [1.0; 3]).unwrap();
                let judge = crate::body::FinishJudge(judged);
                let verdict = crate::body::judged_between_calls(body, judge);
                assert_eq!(verdict, Ok(Some(true)));
                JUDGE_HOLDS.load(Ordering::SeqCst)
            };
            let only_the_apps = |when: &str| {
                assert_eq!(call(), app, "{when}");
                assert!(workers().iter().all(|&m| m == app), "{when}: workers");
                assert!(threads().iter().all(|&m| m == app), "{when}: threads");
                assert_eq!(judge(), app, "{when}: judge");
                let idle = IDLE.lock().unwrap();
                assert!(idle.iter().all(|k| held(k) == app), "{when}: idle kernels");
            };
            only_the_apps("before");

            let own = with_memos_of_its_own(|| {
                let own = call();
                assert_ne!(own, app);
                assert_eq!(call(), own, "one set for all of the work");
                assert!(workers().iter().all(|&m| m == own), "workers");
                assert!(threads().iter().all(|&m| m == own), "threads");
                assert_eq!(judge(), own, "judge");
                let nested = with_memos_of_its_own(call);
                assert!(nested != own && nested != app);
                assert_eq!(call(), own, "after work inside it on others");
                own
            });
            assert_ne!(own, app);
            only_the_apps("after");

            let failed: Result<()> = with_memos_of_its_own(|| {
                run("fails", |_| {
                    Err(SolidError::invalid_input("fails", "on purpose"))
                })
            });
            assert!(failed.is_err());
            only_the_apps("after an error");

            let panicked = catch_unwind(|| with_memos_of_its_own(|| panic!("on purpose")));
            assert!(panicked.is_err());
            only_the_apps("after a panic");
        },
    );
}
