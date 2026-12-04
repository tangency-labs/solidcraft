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
//! Which rigor a design's work runs with is the application's policy ([`follow_designs`]): until
//! the application asks to follow each design's setting, every design certifies, so tests, the
//! kernel rig and any other caller that never asked keep the proofs, whatever the designs they
//! open say.

use std::sync::atomic::{AtomicBool, Ordering};

use solidcraft_kernel_api::runtime::Runtime;
pub use solidcraft_kernel_api::{Certainty, Rigor};

static FOLLOW_DESIGNS: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// This thread follows designs inside [`following_designs`].
    static FOLLOW_HERE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// This thread's rigor ([`with_rigor`]).
    static RIGOR: std::cell::Cell<Rigor> = const { std::cell::Cell::new(Rigor::Certified) };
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
        Self(RETRY_FOLLOWS.with(|c| c.replace(retried)))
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
pub(crate) fn certified_retry_follows() -> bool {
    rigor() == Rigor::Fast && RETRY_FOLLOWS.with(std::cell::Cell::get)
}

/// Whether the kernel's work since a point decided anything by sampling instead of proving it
/// ([`Rigor::Fast`]), as the kernel tells through the kernel layer
/// ([`Runtime::sampling_mark`], [`Runtime::sampled_since`]). Work that sampled nothing gives the
/// same answer run again certified, a refusal included, so a failure of fast work that sampled
/// nothing need not be run again. A kernel that does not tell counts as having sampled.
#[derive(Clone, Copy, Debug)]
pub struct Sampling(Option<solidcraft_kernel_api::SamplingMark>);

impl Sampling {
    /// A mark of the kernel's work from now on.
    #[must_use]
    pub fn start() -> Self {
        Self(crate::backend::Solidcore.sampling_mark())
    }

    /// Whether the kernel took a sampled decision since [`Sampling::start`], on this thread or
    /// any other (so `true` may be another thread's): `false` only when none was taken.
    #[must_use]
    pub fn sampled(&self) -> bool {
        self.0.is_none_or(|m| crate::backend::Solidcore.sampled_since(m))
    }
}

/// Sets this thread's rigor, and tells the kernels the router reaches, giving the one before.
fn set(rigor: Rigor) -> Rigor {
    crate::backend::Solidcore.set_thread_rigor(rigor);
    RIGOR.with(|c| c.replace(rigor))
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

thread_local! {
    /// This thread gave the kernel a body with unchecked faces ([`crate::Body::smlib`]): the
    /// bodies it makes since may carry them on, so their results are asked which they hold.
    static CARRIED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether a result the kernel made on this thread may hold unchecked faces: it ran fast, or a
/// body with unchecked faces went in on it.
pub(crate) fn results_may_be_unchecked() -> bool {
    rigor() == Rigor::Fast || CARRIED.with(std::cell::Cell::get)
}

impl crate::Body {
    /// The faces (indices in the record's face order, sorted) the kernel built with
    /// [`Rigor::Fast`] and has not proved ([`Certainty::Unchecked`]); empty for a body proved
    /// throughout.
    #[must_use]
    pub fn unchecked_faces(&self) -> Vec<usize> {
        self.placing.fast.clone()
    }

    /// This body with `faces` (record face indices) unchecked, as the kernel reported them when it
    /// made the body: what a saved model gives back with the body's record.
    #[must_use]
    pub fn with_unchecked_faces(self, mut faces: Vec<usize>) -> crate::Body {
        faces.sort_unstable();
        faces.dedup();
        if faces == self.placing.fast {
            return self;
        }
        crate::Body { placing: std::sync::Arc::new(crate::body::Placing::unchecked(faces)), ..self }
    }

    /// The body's SMLib form made from its record, its unchecked faces taken as built.
    pub(crate) fn smlib_import(&self) -> solidcraft_smlib::Result<solidcraft_smlib::Brep> {
        let fast = self.unchecked_faces();
        if !fast.is_empty() {
            CARRIED.with(|c| c.set(true));
        }
        solidcraft_smlib::Brep::from_record_unchecked(self.record(), true, &fast)
    }

    /// Proves the body's unchecked faces, `faces` of them (record face indices) or every one,
    /// certified whatever this thread's rigor: what an export, a check on request and a feature
    /// run again certified ask before they read the body as proved. The kernel holding the body
    /// answers ([`solidcraft_kernel_api::HeldBody::check`]); for solidcore's own, its proof. Each
    /// face looked at comes back [`Certainty::Proved`] (within its stated bound),
    /// [`Certainty::Checked`] (within a looser bound) or [`Certainty::Unchecked`] (not proved).
    /// Nothing about the body changes and nothing is refused. A body with no unchecked face
    /// answers at once.
    ///
    /// # Errors
    ///
    /// A cancel; the kernel's refusal of the record.
    pub fn prove(&self, faces: Option<&[usize]>) -> crate::Result<Proved> {
        let fast = self.unchecked_faces();
        let asked: Vec<usize> = fast.iter().copied().filter(|f| faces.is_none_or(|a| a.contains(f))).collect();
        if asked.is_empty() {
            return Ok(Proved::default());
        }
        if let crate::body::RecordCell::Held(cell) = &self.record
            && let Some(numbering) = cell.numbering()
        {
            // The kernel's ids through the held cell's numbering, and its answer back in canonical
            // indices (as every held answer is read).
            let ids: Vec<u64> = asked.iter().filter_map(|&f| numbering.face_id(f)).collect();
            let given = crate::guard("held body proof", || cell.body.prove(Some(&ids)).transpose().map_err(crate::KernelError::from))?;
            if let Some(given) = given {
                let canonical = |id: u64| (0..self.face_count()).find(|&f| numbering.face_id(f) == Some(id));
                let faces = given.into_iter().filter_map(|(id, c)| canonical(id).map(|f| (f, c))).collect();
                return Ok(Proved { faces });
            }
        }
        crate::guard("prove unchecked faces", || {
            let fresh =
                solidcraft_smlib::Brep::from_record_unchecked(self.record(), true, &fast).map_err(|e| crate::KernelError::smlib("SMLib", e))?;
            let proofs = fresh.prove_unchecked(Some(&asked)).map_err(|e| crate::KernelError::smlib("SMLib", e))?;
            Ok(Proved { faces: proofs.into_iter().map(|(f, p)| (f, certainty(p))).collect() })
        })
    }
}

/// solidcore's answer for one face as the kernel layer's certainty.
pub(crate) fn certainty(p: solidcore_ops::blend_definition::FaceProof) -> Certainty {
    use solidcore_ops::blend_definition::FaceProof;
    match p {
        FaceProof::Proved => Certainty::Proved,
        FaceProof::Rebounded => Certainty::Checked,
        FaceProof::NotProved => Certainty::Unchecked,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thread_certifies_outside_the_scope_and_gets_its_own_back() {
        assert_eq!(rigor(), Rigor::Certified);
        assert!(solidcore_ops::session::certifies());
        let (inner, kernel, nested) = with_rigor(Rigor::Fast, || (rigor(), solidcore_ops::session::certifies(), with_rigor(Rigor::Certified, rigor)));
        assert_eq!((inner, kernel, nested), (Rigor::Fast, false, Rigor::Certified));
        assert_eq!(rigor(), Rigor::Certified, "the rigor is restored");
        assert!(solidcore_ops::session::certifies(), "and the kernel's");
        let caught = std::panic::catch_unwind(|| with_rigor(Rigor::Fast, || panic!("inside")));
        assert!(caught.is_err());
        assert_eq!(rigor(), Rigor::Certified, "restored after a panic too");
    }

    #[test]
    fn work_off_the_scope_runs_on_threads_at_the_callers_rigor() {
        let on_threads = with_rigor(Rigor::Fast, || crate::par::map_on_threads(&[1, 2, 3, 4], 4, |_| (rigor(), solidcore_ops::session::certifies())));
        assert!(on_threads.iter().all(|c| *c == Some((Rigor::Fast, false))), "{on_threads:?}");
    }

    #[test]
    fn designs_certify_until_the_application_follows_them() {
        assert_eq!(for_design(false), Rigor::Certified, "nobody asked: certified");
        assert_eq!(following_designs(|| (for_design(false), for_design(true))), (Rigor::Fast, Rigor::Certified));
        assert_eq!(for_design(false), Rigor::Certified, "only inside the scope");
    }

    /// A round of no exact class (two cylinders' quartic tee edge): built fast, its faces come
    /// back unchecked and stay so through a placement; the body goes in again with them taken
    /// as built (never refused), and proving it gives each a certainty. Built certified, nothing
    /// is unchecked. Both are the same round.
    #[test]
    fn a_round_built_fast_is_unchecked_taken_and_proved_on_request() {
        use crate::{BoolOp, boolean, cylinder, fillet};
        use solidcore_record::Vec3;
        let post = cylinder(Vec3::ZERO, Vec3::Z, 5.0, 20.0).unwrap();
        let arm = cylinder(Vec3::new(0.0, 0.0, 10.0), Vec3::X, 3.0, 15.0).unwrap();
        let tee = boolean(&post, &arm, BoolOp::Union).unwrap().unwrap();
        let foot = Vec3::new((25.0f64 - 9.0).sqrt(), 0.0, 13.0);
        let proved = fillet(&tee, &[foot], 1.0).unwrap();
        assert!(proved.unchecked_faces().is_empty(), "built certified");
        assert_eq!(proved.prove(None).unwrap(), Proved::default(), "nothing to prove");
        let fast = with_rigor(Rigor::Fast, || fillet(&tee, &[foot], 1.0)).unwrap();
        let unchecked = fast.unchecked_faces();
        assert!(!unchecked.is_empty(), "the round's faces come back unchecked");
        assert!(!serde_json::to_string(fast.record()).unwrap().contains("uncertified"), "the record is as on main");
        assert!(fast.smlib().is_ok(), "a certified thread takes the body: {:?}", fast.smlib_refusal());
        let moved = crate::transform_matrix(&fast, [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [5., 0., 0., 1.]]).unwrap();
        assert_eq!(moved.unchecked_faces(), unchecked, "a placement keeps the faces' certainty");
        let proof = fast.prove(None).unwrap();
        assert_eq!(proof.faces.iter().map(|(f, _)| *f).collect::<Vec<_>>(), unchecked, "each unchecked face is looked at");
        assert_eq!(fast.unchecked_faces(), unchecked, "proving changes nothing about the body");
        use solidcraft_geom::MeshGeom as _;
        let volume = |b: &crate::Body| b.mesh(&crate::MeshTolerance::chord(1e-3)).unwrap().measure().volume;
        let (a, b) = (volume(&proved), volume(&fast));
        assert!((a - b).abs() < 1e-6 * a, "the same round: {a} vs {b}");
    }

    /// A round built fast with a definition to approximate (two cylinders' quartic tee edge)
    /// samples, and the kernel says so through the kernel layer.
    #[test]
    fn a_round_built_fast_tells_it_sampled() {
        use crate::{BoolOp, boolean, cylinder, fillet};
        use solidcore_record::Vec3;
        let post = cylinder(Vec3::ZERO, Vec3::Z, 5.0, 20.0).unwrap();
        let arm = cylinder(Vec3::new(0.0, 0.0, 10.0), Vec3::X, 3.0, 15.0).unwrap();
        let tee = boolean(&post, &arm, BoolOp::Union).unwrap().unwrap();
        let foot = Vec3::new((25.0f64 - 9.0).sqrt(), 0.0, 13.0);
        let sampling = Sampling::start();
        let fast = with_rigor(Rigor::Fast, || fillet(&tee, &[foot], 1.0)).unwrap();
        assert!(!fast.unchecked_faces().is_empty());
        assert!(sampling.sampled(), "a fast round samples");
    }

    /// A shell of a square-to-circle loft (its twisted sides B-splines, so each wall is a net
    /// of their offset): built fast, the walls' nets are sampled, not proved, and come back
    /// unchecked; the body goes in again on a certified thread with them taken as built, and
    /// proving it gives each a certainty. Built certified, nothing is unchecked. Both are the
    /// same shell, to the sheets' tolerance.
    #[test]
    fn a_shell_built_fast_has_its_walls_unchecked_taken_and_proved_on_request() {
        use solidcore_record::{Loop2, Plane, Vec2, Vec3};
        use solidcraft_geom::PlaneGeom as _;
        let sq = Loop2::polygon(&[Vec2::new(-20.0, -20.0), Vec2::new(20.0, -20.0), Vec2::new(20.0, 20.0), Vec2::new(-20.0, 20.0)]);
        let loft = crate::loft(&[(Plane::XY, sq), (Plane::XY.offset(40.0), Loop2::circle(Vec2::ZERO, 10.0))]).unwrap();
        let top = Vec3::new(0.0, 0.0, 40.0);
        let proved = crate::shell(&loft, &[top], 1.0).unwrap();
        assert!(proved.unchecked_faces().is_empty(), "built certified");
        let fast = with_rigor(Rigor::Fast, || crate::shell(&loft, &[top], 1.0)).unwrap();
        let unchecked = fast.unchecked_faces();
        assert!(!unchecked.is_empty(), "the walls' sampled nets come back unchecked");
        assert!(fast.smlib().is_ok(), "a certified thread takes the body: {:?}", fast.smlib_refusal());
        let proof = fast.prove(None).unwrap();
        assert_eq!(proof.faces.iter().map(|(f, _)| *f).collect::<Vec<_>>(), unchecked, "each unchecked face is looked at");
        assert!(proof.count(Certainty::Unchecked) == 0, "every sampled wall proves: {proof:?}");
        use solidcraft_geom::MeshGeom as _;
        let volume = |b: &crate::Body| b.mesh(&crate::MeshTolerance::chord(1e-3)).unwrap().measure().volume;
        let (a, b) = (volume(&proved), volume(&fast));
        assert!((a - b).abs() < 1e-6 * a, "the same shell: {a} vs {b}");
    }
}
