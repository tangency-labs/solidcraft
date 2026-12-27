//! "Certify geometry" as the kernel layer carries it ([`Rigor`], [`Certainty`] in
//! `solidcraft-kernel-api`): whether the work a design runs proves the bounds of the
//! approximations it builds (a blend's net, a corner patch, an offset sheet) or decides them by
//! sampling the exact definition, the design's choice (`Document::certify_geometry`). With
//! [`Rigor::Fast`] the blends are built several times faster, and the faces so built come back
//! [`Certainty::Unchecked`]: the body keeps that per face ([`crate::Body::unchecked_faces`]), on
//! the application's side, and hands it back to the kernel whenever the body goes in again, so
//! the kernel takes those faces with their stated bounds and never refuses them for want of a
//! proof. They are proved only when something asks ([`crate::Body::prove`]: an export, a check
//! on request, a feature that fails and is run again certified).
//!
//! The evaluation installs the rigor around a design's work with [`with_rigor`], as it installs
//! its validation mode ([`crate::validating`]); the worker threads the kernel starts run under the
//! same rigor ([`crate::par`]), and each kernel the router reaches is told it
//! ([`solidcraft_kernel_api::runtime::Runtime::set_thread_rigor`]). Outside [`with_rigor`] every
//! call is [`Rigor::Certified`].
//!
//! On scx, [`Rigor::Fast`] runs each call under scx's `Proofs::Sample` (decision 35, set in
//! [`crate::scx::with_cx`]): refinement-only proofs (a net's or trim's recorded bound) are
//! deferred and the entity's record says so, and at scx's named sites a decision is taken on a
//! sample, as the pin took it, its record Decided. A build that keeps a sampled or deferred answer marks the edge or
//! vertex, and [`crate::Body::prove`] reports the faces on such an entity as
//! [`Certainty::Unchecked`].
//!
//! Which rigor a design's work runs with is the application's policy ([`follow_designs`]): until
//! the application asks to follow each design's setting, every design certifies, so tests, the
//! kernel rig and any other caller that never asked keep the proofs, whatever the designs they
//! open say.

use std::sync::atomic::{AtomicBool, Ordering};

pub use solidcraft_kernel_api::{Certainty, Rigor};

static FOLLOW_DESIGNS: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// This thread follows designs inside [`following_designs`].
    static FOLLOW_HERE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// This thread's rigor ([`with_rigor`]).
    static RIGOR: std::cell::Cell<Rigor> = const { std::cell::Cell::new(Rigor::Certified) };
    /// This thread's work is a second try ([`second_try`]).
    static SECOND_TRY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// From now on, each design's work runs with the rigor of the design's own "Certify geometry"
/// setting ([`for_design`]). The application calls it once as it starts (the app, the CLI's
/// commands that evaluate designs, the MCP server); without it every design certifies.
pub fn follow_designs() {
    FOLLOW_DESIGNS.store(true, Ordering::Relaxed);
}

/// [`follow_designs`] for the work `f` runs on this thread alone, for tests of the setting: the
/// tests beside them, on other threads, keep certifying.
#[doc(hidden)]
pub fn following_designs<R>(f: impl FnOnce() -> R) -> R {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            FOLLOW_HERE.with(|c| c.set(self.0));
        }
    }
    let _restore = Restore(FOLLOW_HERE.with(|c| c.replace(true)));
    f()
}

/// The rigor of the work of a design whose "Certify geometry" setting is `certify`: its setting
/// once the application follows designs ([`follow_designs`], [`following_designs`]), otherwise
/// always [`Rigor::Certified`].
#[must_use]
pub fn for_design(certify: bool) -> Rigor {
    let follow = FOLLOW_DESIGNS.load(Ordering::Relaxed) || FOLLOW_HERE.with(std::cell::Cell::get);
    if certify || !follow { Rigor::Certified } else { Rigor::Fast }
}

/// Runs `f` with this thread's kernel work at `rigor`, restoring the thread's own afterwards, also
/// when `f` panics.
pub fn with_rigor<R>(rigor: Rigor, f: impl FnOnce() -> R) -> R {
    struct Restore(Rigor);
    impl Drop for Restore {
        fn drop(&mut self) {
            set(self.0);
        }
    }
    let _restore = Restore(set(rigor));
    f()
}

/// This thread's rigor ([`with_rigor`]; [`Rigor::Certified`] outside it).
#[must_use]
pub fn rigor() -> Rigor {
    RIGOR.with(std::cell::Cell::get)
}

thread_local! {
    /// A failure of this thread's work is run again certified ([`CertifiedRetry`]).
    static RETRY_FOLLOWS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// This thread's fast work worded a refusal by its rigor inside a [`CertifiedRetry`]
    /// ([`worded_by_rigor`]).
    static WORDING_LEFT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// While it lives, a failure of this thread's work is run again certified: the evaluation runs a
/// feature that fails with "Certify geometry" off once more with the proofs, and reports that
/// run's result. A refusal of the fast run is never shown, so the work that only words a refusal
/// (a shell's search for a thinner wall that builds) is left to the certified run, whose refusal
/// is the one reported. Dropped, the thread's own setting is back, also on a panic.
#[must_use = "the scope ends when the value is dropped"]
pub struct CertifiedRetry(bool);

impl CertifiedRetry {
    /// A failure of this thread's work from now on is run again certified when `retried`.
    pub fn follows(retried: bool) -> Self {
        WORDING_LEFT.with(|c| c.set(false));
        Self(RETRY_FOLLOWS.with(|c| c.replace(retried)))
    }

    /// Whether work inside this scope worded its refusal by its rigor (left to the certified run,
    /// or tried fast where none follows): the fast run's refusal is then not what the certified
    /// run would say, whatever its kind, so it is neither final nor kept, and the certified run
    /// must follow.
    #[must_use]
    pub fn worded_by_rigor(&self) -> bool {
        WORDING_LEFT.with(std::cell::Cell::get)
    }
}

impl Drop for CertifiedRetry {
    fn drop(&mut self) {
        RETRY_FOLLOWS.with(|c| c.set(self.0));
    }
}

/// Runs `f` with its failures run again certified ([`CertifiedRetry`]).
pub fn with_certified_retry<R>(f: impl FnOnce() -> R) -> R {
    let _retried = CertifiedRetry::follows(true);
    f()
}

/// Whether a refusal of this thread's work now is dropped for a certified run of the same work
/// ([`CertifiedRetry`]): fast work inside it. Certified work is never run again, so its
/// refusals are always worded in full.
#[must_use]
pub fn certified_retry_follows() -> bool {
    rigor() == Rigor::Fast && RETRY_FOLLOWS.with(std::cell::Cell::get)
}

/// Whether this thread is inside a [`CertifiedRetry`] scope whose failures are run again
/// certified, for the work it hands to other threads ([`within_retry`]).
#[must_use]
pub fn retry_follows() -> bool {
    RETRY_FOLLOWS.with(std::cell::Cell::get)
}

/// Runs `f` on this thread inside the [`CertifiedRetry`] scope of the thread that handed it the
/// work (`retried`, its [`retry_follows`]), this thread's own scope back afterwards, also on a
/// panic. Whether `f` worded a refusal by its rigor ([`worded_by_rigor`]) comes back with its
/// result, for the handing thread to note in its own scope.
pub fn within_retry<R>(retried: bool, f: impl FnOnce() -> R) -> (R, bool) {
    struct Restore(bool, bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            RETRY_FOLLOWS.with(|c| c.set(self.0));
            WORDING_LEFT.with(|c| c.set(self.1));
        }
    }
    let _restore = Restore(RETRY_FOLLOWS.with(|c| c.replace(retried)), WORDING_LEFT.with(|c| c.replace(false)));
    let r = f();
    (r, WORDING_LEFT.with(std::cell::Cell::get))
}

/// Notes that this thread's fast work worded a refusal by its rigor: it left the wording to the
/// certified run that follows it ([`certified_retry_follows`]), or worded it from fast work where
/// none follows ([`CertifiedRetry::worded_by_rigor`]).
pub fn worded_by_rigor() {
    WORDING_LEFT.with(|c| c.set(true));
}

/// Sets this thread's rigor, and tells the kernels the router reaches, giving the one before.
fn set(rigor: Rigor) -> Rigor {
    RIGOR.with(|c| c.replace(rigor))
}

/// Runs `f` with this thread's kernel work a second try of work whose result the body check refused,
/// where `on` (main's #38767). scx gives no result it knows to be less exact than one its check
/// refused, so its operations answer a second try as they answer a first; the scope is kept so that
/// the evaluation can say which run it is, and the workers it starts with it
/// ([`crate::par::map_on_threads`]). The thread's own setting is back afterwards, also when `f`
/// panics.
pub fn second_try<R>(on: bool, f: impl FnOnce() -> R) -> R {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            SECOND_TRY.with(|c| c.set(self.0));
        }
    }
    let _restore = Restore(SECOND_TRY.with(|c| c.replace(on)));
    f()
}

/// Whether this thread's work is a second try ([`second_try`]).
#[must_use]
pub(crate) fn is_second_try() -> bool {
    SECOND_TRY.with(std::cell::Cell::get)
}

/// What proving a body's unchecked faces gave ([`crate::Body::prove`]): how many faces each
/// certainty, the certainty of every face looked at, and the faces' certainty after.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Proved {
    /// Each face looked at (its index in the body's face order) and its certainty after the proof.
    pub faces: Vec<(usize, Certainty)>,
}

impl Proved {
    /// How many faces came out with `certainty`.
    #[must_use]
    pub fn count(&self, certainty: Certainty) -> usize {
        self.faces.iter().filter(|(_, c)| *c == certainty).count()
    }

    /// The faces still unchecked after the proof, in order.
    #[must_use]
    pub fn unchecked(&self) -> Vec<usize> {
        self.faces.iter().filter(|(_, c)| *c == Certainty::Unchecked).map(|(f, _)| *f).collect()
    }
}

impl crate::Body {
    /// The faces the kernel built with [`Rigor::Fast`] and has not proved
    /// ([`Certainty::Unchecked`]), in face order: those whose scx records are Sampled or Deferred
    /// (a skipped gap proof on an edge or vertex of the face, or the face's own skipped fit
    /// proof). Read from the body's records, so it costs no check; none for a body built
    /// certified, a mesh body or another kernel's.
    #[must_use]
    pub fn unchecked_faces(&self) -> Vec<usize> {
        self.scx_held().map(crate::scx::queries::unchecked).unwrap_or_default()
    }

    /// The proofs the steps that made the body owe, by name (scx's `Owed`, e.g. `WallsFold`,
    /// `SurfaceHealth`): each a check the kernel sampled rather than proved, whatever "Certify
    /// geometry" said, where it has no proof yet (decision 68). Shown with the body's details as
    /// "sampled, not proved", in words ([`crate::sampled_check`]); a feature warns of them only with "Certify geometry" on. Read from
    /// the body's records, so it costs no check; none for a body every step of which was proved,
    /// a mesh body or another kernel's.
    #[must_use]
    pub fn sampled_not_proved(&self) -> Vec<String> {
        self.scx_held().map(crate::scx::queries::sampled_not_proved).unwrap_or_default()
    }

    /// This body with `faces` unchecked, as a saved model reports them. The body's records come
    /// back with it (`scx_record`) and say which faces are unchecked, so the body as it is.
    #[must_use]
    pub fn with_unchecked_faces(self, faces: Vec<usize>) -> crate::Body {
        let _ = faces;
        self
    }

    /// Proves the body's unchecked faces, `faces` of them or every one: what an export, a check
    /// on request and a feature run again certified ask before they read the body as proved.
    /// scx's full check under `Proofs::Prove` proves every bound it reads, a Deferred record's
    /// too: where it proves the body (finds nothing and leaves nothing undecided), each face
    /// looked at is [`Certainty::Proved`], else [`Certainty::Unchecked`], kept as built. The
    /// records are the body's and stay as they are, so the faces stay marked. A body with no
    /// unchecked face answers at once.
    ///
    /// # Errors
    ///
    /// The check's own failure (cancelled, or scx could not run it).
    pub fn prove(&self, faces: Option<&[usize]>) -> crate::Result<Proved> {
        let open = self.unchecked_faces();
        let looked: Vec<usize> = match faces {
            Some(f) => open.into_iter().filter(|x| f.contains(x)).collect(),
            None => open,
        };
        if looked.is_empty() {
            return Ok(Proved::default());
        }
        let report = with_rigor(Rigor::Certified, || crate::full_check_report(self))?;
        let certainty = certainty_by(&report);
        Ok(Proved { faces: looked.into_iter().map(|f| (f, certainty)).collect() })
    }

    /// [`Self::prove`] of every unchecked face, read from `report`: this body's full check made
    /// certified ([`crate::full_check_report`]), for a caller that has it already.
    #[must_use]
    pub fn proved_by(&self, report: &crate::FullCheckReport) -> Proved {
        let certainty = certainty_by(report);
        Proved { faces: self.unchecked_faces().into_iter().map(|f| (f, certainty)).collect() }
    }
}

/// The certainty the certified full check `report` gives a body's unchecked faces.
fn certainty_by(report: &crate::FullCheckReport) -> Certainty {
    if report.proves() { Certainty::Proved } else { Certainty::Unchecked }
}

/// `body` with its blend faces unchecked when this thread is [`Rigor::Fast`]. On scx every face
/// is proved as it is built at every rigor (the module docs), so none is unchecked: `body` comes
/// back as it is.
#[must_use]
pub fn with_fast_blend_faces(body: crate::Body) -> crate::Body {
    body
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A wall 4 mm thick along a control-point spline on a plate, built fast, the round at its foot
    /// deleted again (#41736): a certifying thread, as Measure's is, takes the part, also as it is
    /// saved and read back. On either side of the wall, at two sizes; the volume is that of the part
    /// before the round, and as many faces are unchecked as before it. Main's test also pins one
    /// unchecked face, solidcore's fitted offset; which of its faces scx leaves unproved is its own.
    #[test]
    fn a_round_deleted_from_a_fast_body_leaves_its_faces_unchecked() {
        use solidcraft_values::{Plane, Seg2, Vec2, Vec3};
        let line = Seg2::Cubic { p0: Vec2::new(0.0, 45.0), p1: Vec2::new(30.0, 45.0), p2: Vec2::new(60.0, 51.0), p3: Vec2::new(90.0, 51.0) };
        let part = with_rigor(Rigor::Fast, || {
            let sheet = crate::extrude_sheet(&Plane::XY, &[vec![line]], 0.0, 24.0).unwrap();
            let wall = crate::thicken(&sheet, 4.0, false).unwrap();
            let plate = crate::box_solid(Vec3::ZERO, Vec3::new(90.0, 90.0, 4.0)).unwrap();
            crate::boolean(&plate, &wall, crate::BoolOp::Union).unwrap().unwrap()
        });
        let want = crate::measure(&part).unwrap().volume;
        // the middle of the foot on either side: the spline's own, and 4 mm off it
        let (own, off) = (Vec3::new(45.0, 48.0, 4.0), Vec3::new(45.0, 44.0, 4.0));
        for (foot, radius) in [(own, 3.0), (own, 1.0), (off, 3.0)] {
            let sharp = with_rigor(Rigor::Fast, || {
                let rounded = crate::fillet(&part, &[foot], radius).unwrap();
                let history = rounded.history().unwrap();
                let copied = |f: usize| history.faces[f].origins.iter().any(|o| matches!(o, crate::history::FaceOrigin::Face { .. }));
                let round: Vec<usize> = (0..rounded.face_count()).filter(|&f| !copied(f)).collect();
                crate::delete_faces(&rounded, &round).unwrap()
            });
            let what = format!("{radius} mm at y {}", foot.y);
            assert_eq!((sharp.face_count(), sharp.unchecked_faces().len()), (part.face_count(), part.unchecked_faces().len()), "{what}");
            let read = crate::decode_native_body(&crate::encode_native_body(&sharp).unwrap()).unwrap();
            let got = crate::measure(&read).unwrap().volume;
            assert!((got - want).abs() < 1e-6 * want, "{what}: {got} for {want}");
        }
    }

    #[test]
    fn a_thread_certifies_outside_the_scope_and_gets_its_own_back() {
        assert_eq!(rigor(), Rigor::Certified);
        let (inner, nested) = with_rigor(Rigor::Fast, || (rigor(), with_rigor(Rigor::Certified, rigor)));
        assert_eq!((inner, nested), (Rigor::Fast, Rigor::Certified));
        assert_eq!(rigor(), Rigor::Certified, "the rigor is restored");
        let caught = std::panic::catch_unwind(|| with_rigor(Rigor::Fast, || panic!("inside")));
        assert!(caught.is_err());
        assert_eq!(rigor(), Rigor::Certified, "restored after a panic too");
    }

    #[test]
    fn a_second_try_lasts_for_its_own_work() {
        assert!(!is_second_try());
        assert_eq!(second_try(true, || (is_second_try(), second_try(false, is_second_try))), (true, false));
        assert!(std::panic::catch_unwind(|| second_try(true, || panic!("inside"))).is_err());
        assert!(!is_second_try(), "restored after a panic too");
    }

    #[test]
    fn work_off_the_scope_runs_on_threads_at_the_callers_rigor() {
        let on_threads = with_rigor(Rigor::Fast, || crate::par::map_on_threads(&[1, 2, 3, 4], 4, |_| rigor()));
        assert!(on_threads.iter().all(|c| *c == Some(Rigor::Fast)), "{on_threads:?}");
    }

    #[test]
    fn designs_certify_until_the_application_follows_them() {
        assert_eq!(for_design(false), Rigor::Certified, "nobody asked: certified");
        assert_eq!(following_designs(|| (for_design(false), for_design(true))), (Rigor::Fast, Rigor::Certified));
        assert_eq!(for_design(false), Rigor::Certified, "only inside the scope");
    }

    /// A round of no exact class (two cylinders' quartic tee edge), built fast and built
    /// certified: scx proves every face it builds, so neither has an unchecked face, proving
    /// either gives nothing, and both are the same round.
    #[test]
    fn a_round_built_fast_is_proved_like_one_built_certified() {
        use crate::{BoolOp, boolean, cylinder, fillet};
        use solidcraft_values::Vec3;
        let post = cylinder(Vec3::ZERO, Vec3::Z, 5.0, 20.0).unwrap();
        let arm = cylinder(Vec3::new(0.0, 0.0, 10.0), Vec3::X, 3.0, 15.0).unwrap();
        let tee = boolean(&post, &arm, BoolOp::Union).unwrap().unwrap();
        let foot = Vec3::new((25.0f64 - 9.0).sqrt(), 0.0, 13.0);
        let proved = fillet(&tee, &[foot], 1.0).unwrap();
        let fast = with_rigor(Rigor::Fast, || fillet(&tee, &[foot], 1.0)).unwrap();
        // scx leaves no face unchecked at any rigor (solidcore left the round's faces so).
        assert!(proved.unchecked_faces().is_empty() && fast.unchecked_faces().is_empty());
        assert_eq!(fast.prove(None).unwrap(), Proved::default(), "nothing to prove");
        let volume = |b: &crate::Body| b.volume_at(1e-6).unwrap();
        let (a, b) = (volume(&proved), volume(&fast));
        assert!((a - b).abs() < 1e-6 * a, "the same round: {a} vs {b}");
    }
}
