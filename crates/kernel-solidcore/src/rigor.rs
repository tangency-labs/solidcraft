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

pub use solidcraft_kernel_api::rigor::{
    CertifiedRetry, certified_retry_follows, follow_designs, following_designs, for_design, retry_follows, rigor, within_retry, worded_by_rigor,
};
use solidcraft_kernel_api::runtime::Runtime;
pub use solidcraft_kernel_api::{Certainty, Rigor};

/// Runs `f` with this thread's kernel work at `rigor`, restoring the thread's own afterwards, also
/// when `f` panics; solidcore is told each ([`Runtime::set_thread_rigor`]).
pub fn with_rigor<R>(rigor: Rigor, f: impl FnOnce() -> R) -> R {
    solidcraft_kernel_api::rigor::with_rigor_told(
        rigor,
        |r| {
            crate::backend::Solidcore.set_thread_rigor(r);
        },
        f,
    )
}

/// Runs `f` with this thread's kernel work a second try of work whose result the body check refused,
/// where `on` ([`Runtime::set_thread_second_try`]), the thread's own setting back afterwards, also
/// when `f` panics.
pub fn second_try<R>(on: bool, f: impl FnOnce() -> R) -> R {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            crate::backend::Solidcore.set_thread_second_try(self.0);
        }
    }
    let _restore = Restore(crate::backend::Solidcore.set_thread_second_try(on));
    f()
}

/// Whether this thread's kernel work is a second try ([`second_try`]), for the work it hands to
/// other threads.
pub(crate) fn is_second_try() -> bool {
    solidcore_ops::session::second_try()
}

/// What proving a body's unchecked faces gave ([`crate::Body::prove`]): kernel-api's value, so a
/// build with no kernel names it too.
pub use solidcraft_kernel_api::rigor::Proved;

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

/// Notes that a body whose unchecked faces are `faces` goes to the kernel on this thread
/// ([`results_may_be_unchecked`]); none of them changes nothing.
pub(crate) fn carries(faces: &[usize]) {
    if !faces.is_empty() {
        CARRIED.with(|c| c.set(true));
    }
}

/// Faces of `record` whose surface is a blend (a fillet, a round, or an offset sheet kept as a
/// blend), in face order.
#[must_use]
pub fn blend_face_indices(record: &solidcore_record::brep::Brep) -> Vec<usize> {
    record
        .faces
        .iter()
        .enumerate()
        .filter_map(|(i, face)| matches!(face.surface, solidcore_record::brep::Surface::Blend { .. }).then_some(i))
        .collect()
}

/// `body` with its blend faces unchecked when this thread is [`Rigor::Fast`] and the body does not
/// already name any. A certified thread, a mesh, and a body that already names unchecked faces are
/// unchanged.
///
/// This is not applied while a record is decoded. That decode is cached by the records' digest,
/// which does not include this thread's rigor, so a fast inference stored there would later be
/// handed to a certifying read.
#[must_use]
pub fn with_fast_blend_faces(body: crate::Body) -> crate::Body {
    if rigor() != Rigor::Fast || !body.unchecked_faces().is_empty() || body.is_mesh() {
        return body;
    }
    let faces = blend_face_indices(body.record());
    if faces.is_empty() { body } else { body.with_unchecked_faces(faces) }
}

/// The faces of a result that are its operands' unchecked faces, or pieces of them, by the result's
/// history over `operands`: what an operation that copies faces, proving nothing, hands to
/// [`crate::Body::with_unchecked_faces`]. A face's stated bound is copied with it, so a result that
/// forgot the face was unchecked would have a certifying read refuse it.
pub(crate) fn unchecked_from(history: &crate::history::History, operands: &[&crate::Body]) -> Vec<usize> {
    use crate::history::FaceOrigin;
    let fast: Vec<Vec<usize>> = operands.iter().map(|b| b.unchecked_faces()).collect();
    if fast.iter().all(Vec::is_empty) {
        return Vec::new();
    }
    let unchecked =
        |o: &FaceOrigin| matches!(o, FaceOrigin::Face { operand, face } if fast.get(*operand).is_some_and(|f| f.binary_search(face).is_ok()));
    history.faces.iter().enumerate().filter(|(_, f)| f.origins.iter().any(unchecked)).map(|(i, _)| i).collect()
}

/// The faces of a result that are its operands' fitted faces ([`crate::Body::fitted_faces`]), or
/// pieces of them, by the result's history over `operands`, each with its fit's bound: what an
/// operation that copies faces hands to [`crate::Body::with_fitted_faces`], as [`unchecked_from`]
/// gives the unchecked ones (#32919). A face of several fitted ones has the largest bound.
pub(crate) fn fitted_from(history: &crate::history::History, operands: &[&crate::Body]) -> Vec<(usize, f64)> {
    use crate::history::FaceOrigin;
    let fitted: Vec<Vec<(usize, f64)>> = operands.iter().map(|b| b.fitted_faces()).collect();
    if fitted.iter().all(Vec::is_empty) {
        return Vec::new();
    }
    let bound = |o: &FaceOrigin| match o {
        FaceOrigin::Face { operand, face } => fitted.get(*operand)?.iter().find(|(f, _)| f == face).map(|&(_, tol)| tol),
        _ => None,
    };
    let of = |origins: &[FaceOrigin]| origins.iter().filter_map(bound).reduce(f64::max);
    history.faces.iter().enumerate().filter_map(|(i, f)| of(&f.origins).map(|tol| (i, tol))).collect()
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
        // A kernel form is made with its body's unchecked faces taken as built, so a body marked
        // otherwise keeps forms of its own rather than share its clones': else a form one of them
        // made would answer for the other, and a face this body leaves unmarked would read as
        // proved by an import that never proved it. A form made already goes with it where every
        // face that form took as built is marked here too (#32919).
        let keeps = self.placing.fast.iter().all(|f| faces.binary_search(f).is_ok());
        let (smlib, ops) = if keeps { (self.smlib.get(), self.ops.get()) } else { (None, None) };
        let fitted = self.placing.fitted.clone();
        crate::Body {
            placing: std::sync::Arc::new(crate::body::Placing::marked(faces, fitted)),
            smlib: std::sync::Arc::new(crate::form_cell::FormCell::seeded(smlib)),
            ops: std::sync::Arc::new(crate::form_cell::FormCell::seeded(ops)),
            ..self
        }
    }

    /// The faces (indices in the body's face order, sorted) its record holds as a net fitted to a
    /// surface the kernel did not keep, each with how far the net may be from it (its fit's
    /// tolerance and its knot removal's), checked at samples, not proved (proved only where the fit
    /// failed and the certified net was written in its place): an offset face whose offset has no
    /// certified sheet it can keep (a crease inside its base, #32919), or that was not asked to
    /// keep it ([`crate::OffsetRecord::Net`]). Every other face of an offset keeps its offset as
    /// its definition. Empty for a body no offset made so.
    #[must_use]
    pub fn fitted_faces(&self) -> Vec<(usize, f64)> {
        self.placing.fitted.clone()
    }

    /// This body with `faces` (record face indices, each with its fit's tolerance) fitted, as the
    /// kernel reported them when it made the body: what a saved model gives back with the body's
    /// record. A face past the body's or a tolerance not positive and finite is left out.
    #[must_use]
    pub fn with_fitted_faces(self, mut faces: Vec<(usize, f64)>) -> crate::Body {
        let count = self.face_count();
        faces.retain(|&(f, tol)| f < count && tol.is_finite() && tol > 0.0);
        faces.sort_unstable_by_key(|&(f, _)| f);
        faces.dedup_by_key(|&mut (f, _)| f);
        if faces == self.placing.fitted {
            return self;
        }
        let fast = self.placing.fast.clone();
        crate::Body { placing: std::sync::Arc::new(crate::body::Placing::marked(fast, faces)), ..self }
    }

    /// This body, just made from a record, with the faces unchecked that its history takes from
    /// unchecked faces of `operands` ([`unchecked_from`]): an operation that copies faces proves
    /// none of them. Without a history it stays as it is.
    #[must_use]
    pub(crate) fn unchecked_as_in(self, operands: &[&crate::Body]) -> crate::Body {
        match self.history().map(|h| unchecked_from(h, operands)) {
            Some(faces) => self.with_unchecked_faces(faces),
            None => self,
        }
    }

    /// The body's SMLib form made from its record, its unchecked faces taken as built.
    pub(crate) fn smlib_import(&self) -> solidcraft_smlib::Result<solidcraft_smlib::Brep> {
        let fast = self.unchecked_faces();
        carries(&fast);
        solidcraft_smlib::Brep::from_record_unchecked(self.record(), true, &fast)
    }

    /// Disposable SMLib round shaft stock, preserving its certified cylinders.
    pub(crate) fn smlib_import_round_shaft(&self) -> solidcraft_smlib::Result<Option<solidcraft_smlib::Brep>> {
        let own = self.own().unwrap_or(self);
        let fast = own.unchecked_faces();
        let shaft = solidcraft_smlib::Brep::from_round_shaft_record(own.record(), true, &fast)?;
        if shaft.is_some() && !fast.is_empty() {
            CARRIED.with(|c| c.set(true));
        }
        Ok(shaft)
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
            let fresh = solidcraft_smlib::Brep::from_record_unchecked(self.record(), true, &fast).map_err(|e| crate::smlib_error("SMLib", e))?;
            let proofs = fresh.prove_unchecked(Some(&asked)).map_err(|e| crate::smlib_error("SMLib", e))?;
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

    /// The faces a fast fillet names survive being saved as a native link and read back, including
    /// on a certifying thread, and a fast join with a box that does not touch it keeps a non-empty
    /// list on the result. A cylinder fillet re-proves, so the list is what this asserts.
    #[test]
    fn a_fast_fillets_unchecked_faces_survive_a_link_and_a_disjoint_join() {
        use crate::{Body, BoolOp, boolean, box_solid, cylinder, fillet};
        use solidcore_record::Vec3;
        let post = cylinder(Vec3::ZERO, Vec3::Z, 5.0, 20.0).unwrap();
        let arm = cylinder(Vec3::new(0.0, 0.0, 10.0), Vec3::X, 3.0, 15.0).unwrap();
        let tee = boolean(&post, &arm, BoolOp::Union).unwrap().unwrap();
        let foot = Vec3::new((25.0f64 - 9.0).sqrt(), 0.0, 13.0);
        let fast = with_rigor(Rigor::Fast, || fillet(&tee, &[foot], 1.0)).unwrap();
        let unchecked = fast.unchecked_faces();
        assert!(!unchecked.is_empty(), "the round's faces come back unchecked");

        let (shared, imported) =
            crate::records_from_bodies("Tee", &[crate::NativeRecordBody { name: "Tee".into(), body: &fast, issues: Vec::new() }]).unwrap();
        assert_eq!(shared.bodies[0].unchecked_faces, unchecked, "the link record stores the list");
        assert_eq!(imported.bodies[0].body.unchecked_faces(), unchecked, "the packaged body keeps it");
        let json = serde_json::to_string(&shared).unwrap();
        assert!(!json.contains("uncertified"), "the saved record does not carry the in-memory mark");
        assert!(json.contains("unchecked_faces"), "the list is in the record");

        // Clone drops the cached digest, and the warning moves it off the recent-imports key.
        // `records_import` rebuilds through `native_part_of`; the shared cache of the original
        // would not.
        let mut missed = shared.as_arc().as_ref().clone();
        missed.warnings.push("cache miss".into());
        let again = crate::records_import(&missed).unwrap();
        assert_eq!(again.bodies[0].body.unchecked_faces(), unchecked, "a native re-import restores the stored list");
        assert!(again.bodies[0].body.smlib().is_ok(), "a certifying thread takes the restored body: {:?}", again.bodies[0].body.smlib_refusal());

        let mut hostile = missed.clone();
        hostile.bodies[0].unchecked_faces.push(10_000);
        hostile.warnings.push("hostile index".into());
        let dropped = crate::records_import(&hostile).unwrap();
        assert_eq!(dropped.bodies[0].body.unchecked_faces(), unchecked, "an index past the body's faces is dropped");

        missed.bodies[0].unchecked_faces.clear();
        let cleared = crate::records_import(&missed).unwrap();
        assert!(cleared.bodies[0].body.unchecked_faces().is_empty(), "a certifying read of a record that names none stays unmarked");

        let stripped = Body::from_record(fast.record().clone()).unwrap();
        assert!(stripped.unchecked_faces().is_empty(), "a record read without the list names none");
        let blends = blend_face_indices(fast.record());
        assert_eq!(blends, unchecked, "the faces built fast are the record's blend faces");
        let inferred = with_rigor(Rigor::Fast, || with_fast_blend_faces(stripped.clone()));
        assert_eq!(inferred.unchecked_faces(), blends, "a fast install names the blend faces of an older record");
        assert!(with_fast_blend_faces(stripped).unchecked_faces().is_empty(), "a certifying install does not");

        let far = box_solid(Vec3::new(1_000.0, 1_000.0, 1_000.0), Vec3::new(1_010.0, 1_010.0, 1_010.0)).unwrap();
        let joined = with_rigor(Rigor::Fast, || boolean(&fast, &far, BoolOp::Union)).unwrap().expect("a disjoint union keeps both solids");
        assert!(!joined.unchecked_faces().is_empty(), "the join keeps unchecked faces on the result");
        assert!(joined.smlib().is_ok(), "a certifying thread takes the joined body: {:?}", joined.smlib_refusal());
    }

    /// #38045: a body of two pieces, one with a round built fast, joined side by side and cut into
    /// its pieces again. Both copy the round's faces with the bounds they state, so both still name
    /// them unchecked, by their own numbering (the plain box comes first and shifts it), and a
    /// certified thread takes the piece.
    #[test]
    fn a_body_joined_of_pieces_and_cut_into_them_keeps_its_unchecked_faces() {
        use crate::{BoolOp, boolean, box_solid, cylinder, fillet};
        use solidcore_record::Vec3;
        let post = cylinder(Vec3::ZERO, Vec3::Z, 5.0, 20.0).unwrap();
        let arm = cylinder(Vec3::new(0.0, 0.0, 10.0), Vec3::X, 3.0, 15.0).unwrap();
        let tee = boolean(&post, &arm, BoolOp::Union).unwrap().unwrap();
        let foot = Vec3::new((25.0f64 - 9.0).sqrt(), 0.0, 13.0);
        let fast = with_rigor(Rigor::Fast, || fillet(&tee, &[foot], 1.0)).unwrap();
        let rounds = fast.unchecked_faces().len();
        assert!(rounds > 0, "the round's faces come back unchecked");
        let far = box_solid(Vec3::new(100.0, 100.0, 100.0), Vec3::new(110.0, 110.0, 110.0)).unwrap();

        let joined = crate::ops::join_pieces(vec![far, fast]).unwrap().unwrap();
        assert_eq!(joined.unchecked_faces().len(), rounds, "the join keeps them");
        assert_eq!(joined.unchecked_faces(), blend_face_indices(joined.record()), "by the joined body's numbering");

        let pieces = joined.lumps().unwrap();
        assert_eq!(pieces.len(), 2);
        for piece in &pieces {
            assert_eq!(piece.unchecked_faces(), blend_face_indices(piece.record()), "by the piece's numbering");
            assert!(piece.smlib().is_ok(), "a certified thread takes the piece: {:?}", piece.smlib_refusal());
        }
        let mut counts: Vec<usize> = pieces.iter().map(|p| p.unchecked_faces().len()).collect();
        counts.sort_unstable();
        assert_eq!(counts, [0, rounds], "the box has none, the tee all");
    }

    /// A post with a round built fast, whose SMLib form another thread made, cut by a certified
    /// thread that never took such a body in: the cut's pieces of the round are as unproved as the
    /// round, and named so, whoever made the form.
    #[test]
    fn a_cut_names_its_unchecked_faces_where_another_thread_made_the_form() {
        use crate::{BoolOp, boolean, box_solid, cylinder, fillet};
        use solidcore_record::Vec3;
        let post = cylinder(Vec3::ZERO, Vec3::Z, 5.0, 20.0).unwrap();
        let arm = cylinder(Vec3::new(0.0, 0.0, 10.0), Vec3::X, 3.0, 15.0).unwrap();
        let tee = boolean(&post, &arm, BoolOp::Union).unwrap().unwrap();
        let foot = Vec3::new((25.0f64 - 9.0).sqrt(), 0.0, 13.0);
        let fast = with_rigor(Rigor::Fast, || fillet(&tee, &[foot], 1.0)).unwrap();
        let rounds = fast.unchecked_faces().len();
        assert!(rounds > 0, "the round's faces come back unchecked");
        // The half of the tee above the arm's axis goes: the round runs all the way about it.
        let above = box_solid(Vec3::new(-10.0, -10.0, 10.0), Vec3::new(20.0, 10.0, 30.0)).unwrap();
        let on_its_own = |f: &(dyn Fn() + Sync)| std::thread::scope(|s| s.spawn(f).join().unwrap());
        on_its_own(&|| assert!(fast.smlib().is_ok(), "{:?}", fast.smlib_refusal()));
        on_its_own(&|| {
            assert!(!CARRIED.with(std::cell::Cell::get), "a new thread");
            let cut = boolean(&fast, &above, BoolOp::Cut).unwrap().unwrap();
            assert!(!cut.unchecked_faces().is_empty(), "the cut keeps a piece of the round");
            assert_eq!(cut.unchecked_faces(), blend_face_indices(cut.record()));
            assert!(cut.smlib().is_ok(), "a certified thread takes the cut: {:?}", cut.smlib_refusal());
        });
    }

    /// A floor 50 wide and a spline wall 25 high to its crest and 25 more back, 100 long, offset
    /// 3 outwards with the corner between them joined, built fast: the wall's net is sampled, so
    /// its face comes back unchecked and a certified thread takes the body as built. Built
    /// certified, nothing is unchecked.
    #[test]
    fn a_joined_offset_built_fast_names_its_unchecked_faces() {
        use crate::surface_offset::offset_surface_with;
        use crate::{OffsetCorners, OffsetRecord};
        use solidcore_record::{Plane, Seg2, Vec2, Vec3};
        let plane = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Y };
        let v = Vec2::new;
        let chain = vec![
            Seg2::Line { a: v(0.0, 0.0), b: v(50.0, 0.0) },
            Seg2::Cubic { p0: v(50.0, 0.0), p1: v(53.0, 25.0 / 3.0), p2: v(56.0, 50.0 / 3.0), p3: v(56.0, 25.0) },
            Seg2::Cubic { p0: v(56.0, 25.0), p1: v(56.0, 100.0 / 3.0), p2: v(53.0, 125.0 / 3.0), p3: v(50.0, 50.0) },
        ];
        let spline = |a: &Seg2, b: &Seg2| matches!((a, b), (Seg2::Cubic { .. }, Seg2::Cubic { .. }));
        let sheet = crate::surfaces::extrude_sheet_whole_curves(&plane, &[chain], 0.0, 100.0, &spline).unwrap();
        assert_eq!(sheet.face_count(), 2, "the floor and the wall");
        let offset = || offset_surface_with(&sheet, &[0, 1], 3.0, 0.01, OffsetCorners::Extended, OffsetRecord::Net).unwrap();
        let (fast, kept_apart) = with_rigor(Rigor::Fast, offset);
        assert!(kept_apart.is_empty(), "joined: {kept_apart:?}");
        let unchecked = fast.unchecked_faces();
        assert!(!unchecked.is_empty(), "the wall's sampled net comes back unchecked");
        assert_eq!(unchecked, blend_face_indices(fast.record()));
        assert!(fast.smlib().is_ok(), "a certified thread takes the body: {:?}", fast.smlib_refusal());
        assert!(offset().0.unchecked_faces().is_empty(), "built certified");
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

    /// A wall of the shell above, built fast, copied out of it (#38550): the copy is as unproved
    /// as the wall, so a certified thread takes it with its stated bound. So is it copied by an
    /// offset of 0, left behind when another face is deleted, or turned over; a face that was
    /// proved is not marked.
    #[test]
    fn a_face_copied_from_a_fast_body_stays_unchecked() {
        use solidcore_record::{Loop2, Plane, Vec2, Vec3};
        use solidcraft_geom::PlaneGeom as _;
        let sq = Loop2::polygon(&[Vec2::new(-20.0, -20.0), Vec2::new(20.0, -20.0), Vec2::new(20.0, 20.0), Vec2::new(-20.0, 20.0)]);
        let loft = crate::loft(&[(Plane::XY, sq), (Plane::XY.offset(40.0), Loop2::circle(Vec2::ZERO, 10.0))]).unwrap();
        let fast = with_rigor(Rigor::Fast, || crate::shell(&loft, &[Vec3::new(0.0, 0.0, 40.0)], 1.0)).unwrap();
        let unchecked = fast.unchecked_faces();
        let wall = *unchecked.first().expect("the walls' sampled nets come back unchecked");
        let proved = (0..fast.face_count()).find(|f| !unchecked.contains(f)).expect("the floor is flat");
        let taken = |body: &crate::Body, marks: usize, what: &str| {
            assert_eq!(body.unchecked_faces().len(), marks, "{what}");
            assert!(body.smlib().is_ok(), "{what}: {:?}", body.smlib_refusal());
        };
        taken(&crate::surfaces::face_sheet(&fast, wall).unwrap(), 1, "the wall alone");
        taken(&crate::surfaces::face_sheet(&fast, proved).unwrap(), 0, "a proved face alone");
        taken(&crate::offset_surface(&fast, &[wall], 0.0, 0.01).unwrap(), 1, "an offset of 0");
        let open = crate::surfaces::remove_faces(&fast, &[proved]).unwrap();
        taken(&open, unchecked.len(), "a proved face deleted");
        taken(&crate::surfaces::reverse_faces(&open, &[]).unwrap(), unchecked.len(), "turned over");
        taken(&crate::surfaces::as_surface(&fast).unwrap(), unchecked.len(), "as a surface");
    }

    /// A wall 4 mm thick along a control-point spline on a plate, built fast, the round at its foot
    /// deleted again (#41736): the wall's second face, a fitted offset, stays unproved, and a
    /// certifying thread, as Measure's is, takes the part. On either side of the wall, at two sizes;
    /// the volume is that of the part before the round.
    #[test]
    fn a_round_deleted_from_a_fast_body_leaves_its_faces_unchecked() {
        use solidcore_record::{Plane, Seg2, Vec2, Vec3};
        let line = Seg2::Cubic { p0: Vec2::new(0.0, 45.0), p1: Vec2::new(30.0, 45.0), p2: Vec2::new(60.0, 51.0), p3: Vec2::new(90.0, 51.0) };
        let part = with_rigor(Rigor::Fast, || {
            let sheet = crate::extrude_sheet(&Plane::XY, &[vec![line]], 0.0, 24.0).unwrap();
            let wall = crate::thicken(&sheet, 4.0, false).unwrap();
            let plate = crate::box_solid(Vec3::ZERO, Vec3::new(90.0, 90.0, 4.0)).unwrap();
            crate::boolean(&plate, &wall, crate::BoolOp::Union).unwrap().unwrap()
        });
        let fitted = part.unchecked_faces().len();
        assert_eq!(fitted, 1, "the offset side of the wall");
        let want = part.volume_at(0.0).unwrap();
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
            assert_eq!((sharp.face_count(), sharp.unchecked_faces().len()), (part.face_count(), fitted), "{what}");
            let read = crate::Body::from_record(sharp.record().clone()).unwrap().with_unchecked_faces(sharp.unchecked_faces());
            assert!(read.smlib().is_ok(), "{what}: {:?}", read.smlib_refusal());
            let got = read.volume_at(0.0).unwrap();
            assert!((got - want).abs() < 1e-6 * want, "{what}: {got} for {want}");
        }
    }

    /// The same shell opened along the edges of one unproved wall (#34051). Opened along one of
    /// them it stays one body with every mark; opened along all of them the wall comes off alone,
    /// with its own mark, and the rest keeps the others.
    #[test]
    fn a_fast_body_opened_along_edges_keeps_its_faces_unchecked() {
        use solidcore_record::{Loop2, Plane, Vec2, Vec3, brep};
        use solidcraft_geom::PlaneGeom as _;
        let sq = Loop2::polygon(&[Vec2::new(-20.0, -20.0), Vec2::new(20.0, -20.0), Vec2::new(20.0, 20.0), Vec2::new(-20.0, 20.0)]);
        let loft = crate::loft(&[(Plane::XY, sq), (Plane::XY.offset(40.0), Loop2::circle(Vec2::ZERO, 10.0))]).unwrap();
        let fast = with_rigor(Rigor::Fast, || crate::shell(&loft, &[Vec3::new(0.0, 0.0, 40.0)], 1.0)).unwrap();
        let unchecked = fast.unchecked_faces();
        let wall = *unchecked.last().expect("the walls' sampled nets come back unchecked");
        let lines = fast.edge_polylines(0.01).unwrap();
        // A point inside each edge of the wall: a drawn point between its ends, or a line's middle.
        let mut round: Vec<Vec3> = Vec::new();
        for l in &fast.record().faces[wall].loops {
            let brep::Loop::Edges { edges } = l else { panic!("the wall has edges") };
            for u in edges {
                let line = &lines[u.edge as usize];
                let inside = if line.len() > 2 { line[line.len() / 2] } else { (line[0] + line[1]) * 0.5 };
                round.push(inside);
            }
        }
        let checked = |body: &crate::Body, faces: usize, marks: usize, what: &str| {
            assert_eq!((body.face_count(), body.unchecked_faces().len()), (faces, marks), "{what}");
            assert!(body.smlib().is_ok(), "{what}: {:?}", body.smlib_refusal());
        };
        let (pieces, rest) = crate::surfaces::unstitch_edges(&fast, &round[..1]).unwrap();
        assert!(pieces.is_empty(), "one edge takes nothing off");
        checked(&rest.unwrap(), fast.face_count(), unchecked.len(), "opened along one edge");
        let (pieces, rest) = crate::surfaces::unstitch_edges(&fast, &round).unwrap();
        assert_eq!(pieces.len(), 1, "the wall comes off");
        checked(&pieces[0], 1, 1, "the wall alone");
        checked(&rest.unwrap(), fast.face_count() - 1, unchecked.len() - 1, "the rest");
    }
}
