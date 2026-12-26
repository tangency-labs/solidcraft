//! T-7759: a turned sphere-seam pass ([`pass_turning_sphere_seams_first`]) that builds and is then
//! discarded leaves nothing behind for the pass that runs after it: that pass gives what it gives
//! with no turned pass tried at all (the pass as before T-7759), to the last bit, and the blend
//! reports the same faces as made ([`Blended::made`], read from the kernel's face log, which
//! the discarded pass wrote to).
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::disallowed_methods
)] // test helpers

use super::*;
use crate::affine::rotation;
use crate::boolean::boolean;
use crate::{make_box, make_sphere, BooleanOp};
use solidcore::topology::edge;

/// Runs `f` with [`TurnedCornerTest`] `how` on this thread, putting back the default after it.
fn with_turned_corner<T>(how: TurnedCornerTest, f: impl FnOnce() -> T) -> T {
    struct Restore;
    impl Drop for Restore {
        fn drop(&mut self) {
            TURNED_CORNER_TEST.with(|c| c.set(TurnedCornerTest::AsItIs));
        }
    }
    let _restore = Restore;
    TURNED_CORNER_TEST.with(|c| c.set(how));
    f()
}

/// The angle in degrees about +Z of the middle of `b`'s seam edge (both its sides on one face).
fn seam_angle(b: &Body) -> f64 {
    let k = Kernel {
        fixes: solidcore::kernel::UpstreamFixes::all(),
        ..Kernel::default()
    };
    let mut brep = b.lock();
    let seam = brep
        .edge_list()
        .to_vec()
        .into_iter()
        .find(|&e| {
            edge::faces(&brep, e, None).unwrap().len() == 1
                && edge::is_seam(&k, &mut brep, e).unwrap()
        })
        .unwrap();
    let interval = brep.edge(seam).unwrap().interval;
    let mid = edge::curve(&brep, seam)
        .unwrap()
        .unwrap()
        .evaluate_point(&k, 0.5 * (interval.min() + interval.max()))
        .unwrap();
    mid.y.atan2(mid.x).to_degrees()
}

/// The sphere r 50 and the box 50 x 50 x 75 with its corner (25, 25) on the sphere's seam,
/// joined (`tests/blend_sphere_seam_corner.rs`), every edge between two faces rounded r 5 with
/// the turned pass run `how`: the body's volume, area and face count, and the faces the blend
/// reports as made.
fn rounded(how: TurnedCornerTest) -> ((f64, f64, usize), Vec<usize>) {
    let sphere = make_sphere([0.0; 3], 50.0).unwrap();
    let bx = make_box([-25.0, -25.0, 0.0], [50.0, 50.0, 75.0]).unwrap();
    let a = (seam_angle(&sphere) - 45.0).to_radians();
    bx.transform(&rotation([0.0; 3], [0.0, 0.0, 1.0], a).unwrap())
        .unwrap();
    let b = boolean(sphere, bx, BooleanOp::Union).unwrap().unwrap();
    let edges: Vec<usize> = {
        let brep = b.lock();
        brep.edge_list()
            .iter()
            .enumerate()
            .filter(|&(_, &e)| edge::faces(&brep, e, None).unwrap().len() == 2)
            .map(|(i, _)| i)
            .collect()
    };
    let made = with_turned_corner(how, || {
        blend(&b, Blend::Round, &edges, &[5.0], &[], Corners::Filled)
            .unwrap()
            .made
    });
    let (rec, order) = b.to_record().unwrap();
    let area = (0..rec.faces.len())
        .map(|i| b.face_area(&order, i, 1e-10).unwrap())
        .sum();
    ((b.volume(1e-8).unwrap(), area, rec.faces.len()), made)
}

#[test]
fn a_discarded_turned_pass_leaves_the_pass_after_it_as_before() {
    let before = rounded(TurnedCornerTest::NotTried);
    let discarded = rounded(TurnedCornerTest::Discarded);
    assert_eq!(discarded.0, before.0, "(volume, area, faces)");
    assert_eq!(discarded.1, before.1, "faces made");
}

/// Writes, as an attempt might, a session to the face log, every note of the trim, an overflow
/// stop and a session note.
fn leave_behind(k: &mut Kernel, stopped: &mut Stopped, trim: &ConcaveTrim) {
    if let Some(log) = k.blend_face_log.as_mut() {
        log.sessions.push(Vec::new());
    }
    trim.taken.set(true);
    trim.auto_turn_asked.set(true);
    trim.met_a_turn.set(true);
    stopped.overflow = Some(Vec::new());
    crate::session::note_back(Some((1, "turned", crate::ErrorClass::Refusal, "x")));
}

/// What `kept_or_put_back` left: (sessions logged, the trim's notes, overflow stopped, a note).
fn left(k: &Kernel, stopped: &Stopped, trim: &ConcaveTrim) -> (usize, [bool; 3], bool, bool) {
    (
        k.blend_face_log.as_ref().unwrap().sessions.len(),
        trim.noted(),
        stopped.overflow.is_some(),
        crate::session::note().is_some(),
    )
}

/// A turned pass refused, or failed, is discarded with all it left behind: the pass after it
/// starts from the face log, trim, stops and note the turned pass was given. One that built
/// keeps them.
#[test]
fn a_discarded_turned_pass_puts_back_what_it_left_behind() {
    type Tried = solidcore::Result<std::result::Result<(), ()>>;
    let outcomes: [(fn() -> Tried, bool); 3] = [
        (|| Ok(Err(())), false),
        (|| Err(SolidError::invalid_input("t", "x")), false),
        (|| Ok(Ok(())), true),
    ];
    for (outcome, kept) in outcomes {
        let mut k = Kernel {
            blend_face_log: Some(BlendFaceLog::default()),
            ..Kernel::default()
        };
        let (mut stopped, trim) = (Stopped::default(), ConcaveTrim::on());
        crate::session::note_back(None);
        let r = kept_or_put_back(&mut k, &mut stopped, &trim, |k, stopped| {
            leave_behind(k, stopped, &trim);
            outcome()
        })
        .unwrap();
        assert_eq!(r.is_some(), kept);
        let expected = if kept {
            (1, [true; 3], true, true)
        } else {
            (0, [false; 3], false, false)
        };
        assert_eq!(left(&k, &stopped, &trim), expected, "kept {kept}");
    }
    crate::session::note_back(None);
}

/// Whether a pass met an edge it could not map is put back with the rest: a discarded pass
/// leaves it as it was given, set or not, and one that built keeps its own.
#[test]
fn a_discarded_turned_pass_puts_back_the_unmapped_edge_note() {
    for given in [false, true] {
        for kept in [false, true] {
            let (mut k, mut stopped) = (Kernel::default(), Stopped::default());
            let trim = ConcaveTrim::on();
            trim.unmapped_edge.set(given);
            let r = kept_or_put_back(&mut k, &mut stopped, &trim, |_, _| {
                trim.unmapped_edge.set(!given);
                Ok(if kept { Ok(()) } else { Err(()) })
            })
            .unwrap();
            assert_eq!(r.is_some(), kept);
            let expected = if kept { !given } else { given };
            assert_eq!(
                trim.unmapped_edge.get(),
                expected,
                "given {given}, kept {kept}"
            );
        }
    }
}
