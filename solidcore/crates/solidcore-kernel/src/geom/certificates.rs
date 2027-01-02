//! Not upstream: the kernel's certificates, one store for every proof whose answer is a fact
//! about content (check-once, solidcore#3551 and its siblings).
//!
//! A proof (a sheet's distance from its offset, a blend's distance from its definition, a
//! curve's least radius of curvature) reads numbers and gives an answer. The same numbers come
//! back again and again: the operation that made them proves them, the record they are written
//! to stores what was proved, the writer proves them for the record, the reader proves them
//! again as it reads the record back, and the check after the feature proves them once more.
//! Each of those is the same proof on the same numbers. A [`Certificates`] store keeps each
//! answer by the 128-bit digest ([`crate::geom::content::Digest`]) of everything the proof reads
//! (what is proved, the numbers, and the kernel inputs where the proof reads any), so the proof
//! runs once and every later stage that meets the same numbers reads its answer.
//!
//! Each answer is kept with its [`Rigor`]: what a kernel with "Certify geometry" off states
//! without proving it is [`Rigor::Stated`], and a kernel that certifies never takes a stated
//! answer for a proof ([`Certificates::get`]). An answer is a fact about content, true on any
//! kernel, so kernels share one store ([`crate::kernel::SharedMemos`]), and the store can be
//! written out beside a model and read back into a kernel of the same build
//! ([`Certificates::entries`], [`Certificates::adopt`]): a digest is the same in every process
//! (the digest's keys are fixed constants), and the caller says whether the entries were
//! made by this kernel build (the build's own stamp, as a model cache is), since a kernel whose
//! proofs changed may prove another answer for the same numbers.
//!
//! Only a proof that finished is kept as an answer, never a refusal or a cancel. That a proof ran to
//! its end and did not prove its numbers is kept apart ([`Certificates::refuse`]), so that it is not
//! run again on them. [`Kernel::memoize_curve_caches`]
//! off (the full, uncached verify mode) neither reads nor keeps anything.
//!
//! Two different contents of at most `n` four-byte coefficients share a digest with probability
//! at most `(n / (2^61 - 1))^2` ([`crate::geom::content::Digest`]): under `2^-82` for 4 MiB of
//! content and under `2^-74` for 64 MiB.
//!
//! Upstream: none (solidcore's own).

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::error::Result;
use crate::geom::content::{Content, ContentId, Digest};
use crate::Kernel;

/// The most answers a store keeps. Each entry is a 16-byte digest and its answer;
/// the bounded FIFO holds just the keys in insertion order, regardless of geometry size.
const MOST_ENTRIES: usize = 1 << 16;

/// How an answer was reached. Ordered: a proof stands for a statement, never the other way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Rigor {
    /// Taken as stated by a kernel with "Certify geometry" off.
    Stated,
    /// Proved.
    Proved,
}

impl Rigor {
    /// The rigor `k` works at: [`Rigor::Stated`] with "Certify geometry" off, else
    /// [`Rigor::Proved`].
    #[must_use]
    pub fn of(k: &Kernel) -> Self {
        if k.uncertified() {
            Self::Stated
        } else {
            Self::Proved
        }
    }
}

/// One kept answer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Certificate {
    /// The answer: a bound, a distance, or `1.0`/`0.0` for a verdict.
    pub value: f64,
    /// How it was reached.
    pub rigor: Rigor,
}

/// What a proof proves, the first thing its key is taken over, so two proofs of the same
/// numbers never share an answer. Fixed numbers: a key written out beside a model and read
/// back names the same proof.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Proof {
    /// A procedural blend's record recertified against its net
    /// ([`crate::surface::procedural_blend::ProceduralBlend::recertify`]).
    ProceduralBlend = 1,
    /// An exact round's record recertified against its net.
    ExactRound = 2,
    /// An offset net's distance from the offset of its base (`offset_net_bound`): the one proof
    /// of an offset sheet, run where the sheet is built, for its record, by the record's writer
    /// and by its reader on the same numbers, whatever text their records hold.
    OffsetNet = 3,
    /// A UV trim's image on its surface bounded against its edge's curve (the trim-image gap of
    /// `query::curve_surface_gap`, its outcome coded as the certificate's value): proved for the
    /// trim's raise where the trim is made, by the body check, and by every operation that meets
    /// the same pair. Was its own memo, of move pairs only, holding 4,096 pairs of at most 8,192
    /// numbers each.
    TrimImageGap = 4,
    /// A cone's (or cylinder's) net enclosed against the cone as it evaluates its points, over
    /// an optional window of the net's parameters (`query::curve_surface_gap`'s
    /// `cone_net_residual_within`): the residual every trim-image gap on the face adds, asked
    /// again for each trim a face move carries, kept or not (#21609).
    ConeNetResidual = 5,
    /// A face's offset by a distance proved neither to collapse nor to fold over the face (the
    /// shell's fold test, `refuse_singular_or_folding_offset` in solidcore-offset, keyed by
    /// `query::face::key_of_face`): only a pass
    /// is kept. A shell the body check refuses is built again certified, and that build asked
    /// the same faces the same test.
    OffsetFold = 6,
    /// Whether a NURB surface's offset by a distance is proved regular and not inside out over a
    /// box of its parameters (`nurb_offset_unfolded` in solidcore-blend: a round's roll-over onto
    /// the face beyond), as a verdict. A round is asked several times over, with each way its
    /// overflow is handled and with its edge split at a seam, and met the same face each time.
    OffsetUnfolded = 7,
    /// One span of a blend's net, between two stations of its definition, bounded against the
    /// definition (`blend::fillet_section::recertify`'s `spans_of_definition`): what an extension
    /// or an offset of a round is made of. A shell tried several ways extends and offsets the same
    /// rounds by the same distances each time.
    BlendSpan = 8,
    /// A blend's net recertified against its definition by the content of both
    /// (`blend::fillet_section::recertify`), for a blend that has no record yet
    /// ([`Self::ProceduralBlend`]): the offset of a round, made again by each try of a shell.
    BlendNet = 9,
    /// A UV trim's image on its surface (or a curve in space) certified to clear a radius of
    /// curvature or a speed over a range of the trim (`nurbs::b_spline_curve::trim_image`), with
    /// the times its pieces polled the kernel's stop: the read's trims, the body check and the
    /// heals ask it of the same trims again. Its value is `2 polls + verdict`, exact below
    /// `2^52` polls.
    TrimImage = 10,
    /// Whether a NURBS surface lies on an analytic surface (`surface::implicit::lies_on`), as a
    /// verdict. Every blend face of a body asks it of its supports and its net whenever the
    /// body is written to its record or read back from it, so each feature of a design asked it
    /// again of every round made before it.
    OnImplicit = 11,
    /// Whether the revolved arc of a circle-class round reads back as a torus from its NURBS
    /// form (`surface::procedural_blend::convert`), as a verdict: asked of each such face
    /// whenever its body is written to its record.
    TorusForm = 12,
}

/// The kernel's store of answers (see the module documentation).
#[derive(Debug, Default)]
pub struct Certificates {
    kept: HashMap<ContentId, Certificate>,
    insertion_order: VecDeque<ContentId>,
    refused: HashSet<ContentId>,
    hits: u64,
    proofs: u64,
}

impl Certificates {
    /// The answers kept.
    #[must_use]
    pub fn len(&self) -> usize {
        self.kept.len()
    }

    /// Whether none is kept.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.kept.is_empty()
    }

    /// How many asks were answered from the store, and how many proofs ran and were kept,
    /// since the store was made (for tests and profiling; they change no answer).
    #[must_use]
    pub fn counts(&self) -> (u64, u64) {
        (self.hits, self.proofs)
    }

    /// The answer kept for `key`, when it was reached at `at_least` or higher.
    pub fn get(&mut self, key: ContentId, at_least: Rigor) -> Option<f64> {
        let hit = self
            .kept
            .get(&key)
            .filter(|c| c.rigor >= at_least)
            .map(|c| c.value);
        if hit.is_some() {
            self.hits += 1;
        }
        hit
    }

    /// Keeps `cert` for `key`. An answer kept already stays unless `cert` is more rigorous.
    /// At capacity, evict only the oldest inserted answer: a large STEP import can exceed
    /// [`MOST_ENTRIES`], and clearing every proved trim gap then makes its check and heal
    /// prove recently computed pairs again.
    pub fn keep(&mut self, key: ContentId, cert: Certificate) {
        if let Some(old) = self.kept.get(&key) {
            if old.rigor >= cert.rigor {
                return;
            }
        } else {
            if self.kept.len() >= MOST_ENTRIES {
                if let Some(oldest) = self.insertion_order.pop_front() {
                    self.kept.remove(&oldest);
                }
            }
            self.insertion_order.push_back(key);
        }
        self.kept.insert(key, cert);
    }

    /// Whether a certifying proof of `key` ran to its end and did not prove it
    /// ([`Self::refuse`]). An answer kept for `key` ([`Self::get`]) is asked first.
    #[must_use]
    pub fn refuses(&self, key: ContentId) -> bool {
        self.refused.contains(&key)
    }

    /// Keeps that a certifying proof of `key` ran to its end and did not prove it: the same
    /// numbers under the same kernel inputs would only fail again. Not for a cancel or a budget
    /// spent, which say nothing of the numbers. Not written out ([`Self::entries`]).
    pub fn refuse(&mut self, key: ContentId) {
        if self.refused.len() >= MOST_ENTRIES {
            self.refused.clear();
        }
        self.refused.insert(key);
    }

    /// Every answer kept, to write out beside a model ([`Self::adopt`] reads them back).
    pub fn entries(&self) -> impl Iterator<Item = (ContentId, Certificate)> + '_ {
        self.kept.iter().map(|(&k, &c)| (k, c))
    }

    /// Takes answers written out by [`Self::entries`]. `same_build` says whether they were made
    /// by this kernel build (the caller's stamp, as its model cache's): answers from another
    /// build are not taken, since its proofs may give other answers for the same numbers.
    pub fn adopt(
        &mut self,
        entries: impl IntoIterator<Item = (ContentId, Certificate)>,
        same_build: bool,
    ) {
        if !same_build {
            return;
        }
        for (key, cert) in entries {
            self.keep(key, cert);
        }
    }
}

/// The store `k` reads and keeps, locked. A panic elsewhere while it was held left only whole
/// entries in it (each insert is one), so it is read on.
pub(crate) fn lock(k: &Kernel) -> MutexGuard<'_, Certificates> {
    k.certificates
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// A store to share between kernels ([`crate::kernel::SharedMemos`]).
pub type SharedCertificates = Arc<Mutex<Certificates>>;

/// The key of `proof` on what `write` writes into the digest, with the kernel's tolerances and
/// fixes when `kernel_inputs` (a proof that reads none of them, a pure function of its numbers,
/// passes `false` and so meets its answer on any kernel). `None` when the kernel keeps no memo
/// ([`Kernel::memoize_curve_caches`] off) or `write` finds content with no digest.
pub(crate) fn key(
    k: &Kernel,
    proof: Proof,
    kernel_inputs: bool,
    write: impl FnOnce(&mut Digest) -> Option<()>,
) -> Option<ContentId> {
    key_digest(k, proof, kernel_inputs, write).map(|d| d.finish())
}

/// [`key`]'s digest before it is finished, for a proof with several answers over the same
/// content (each part of it): the caller writes what tells the parts apart and finishes each,
/// so the content is digested once.
pub(crate) fn key_digest(
    k: &Kernel,
    proof: Proof,
    kernel_inputs: bool,
    write: impl FnOnce(&mut Digest) -> Option<()>,
) -> Option<Digest> {
    if !k.memoize_curve_caches {
        return None;
    }
    let mut d = Digest::new();
    d.tag(0xCE27);
    d.u64(proof as u64);
    if kernel_inputs {
        let _ = std::fmt::write(&mut d, format_args!("{:?}", k.tolerances));
        for (name, on) in k.fixes.flags() {
            d.bool(on);
            let _ = std::fmt::write(&mut d, format_args!("{name}"));
        }
    }
    write(&mut d)?;
    Some(d)
}

/// The key of `proof` on the debug text of `record` (which writes every double so that it reads
/// back exactly), with the kernel's tolerances and fixes ([`key`]).
pub(crate) fn key_of_record(
    k: &Kernel,
    proof: Proof,
    record: &dyn std::fmt::Debug,
) -> Option<ContentId> {
    key(k, proof, true, |d| {
        let _ = std::fmt::write(d, format_args!("\n{record:?}"));
        Some(())
    })
}

/// The key of `proof` on the contents `parts` (each [`Content`]; `None` when one has no digest)
/// and the numbers `numbers`, read by no kernel input ([`key`]).
pub fn key_of_content(
    k: &Kernel,
    proof: Proof,
    parts: &[&dyn Content],
    numbers: &[f64],
) -> Option<ContentId> {
    key(k, proof, false, |d| {
        for part in parts {
            part.content(d)?;
        }
        d.f64s(numbers);
        Some(())
    })
}

/// The answer `prove` gives under `key`: kept from an earlier proof at `rigor` or higher, else
/// proved now and kept at `rigor`. `rigor` is what `prove` reaches: [`Rigor::of`] the kernel for
/// a proof that takes stated values with "Certify geometry" off, [`Rigor::Proved`] for one that
/// proves whatever the setting (a pure function of its numbers), so that what a fast run proved
/// serves the certified run after it. A `None` key (no memo, or content with no digest) proves
/// every time. Only an answer that finished is kept, never an error.
///
/// # Errors
///
/// Those of `prove`.
pub fn proved_once(
    k: &Kernel,
    key: Option<ContentId>,
    rigor: Rigor,
    prove: impl FnOnce() -> Result<f64>,
) -> Result<f64> {
    let Some(key) = key else {
        return prove();
    };
    if let Some(hit) = lock(k).get(key, rigor) {
        return Ok(hit);
    }
    let value = prove()?;
    let mut store = lock(k);
    store.proofs += 1;
    store.keep(key, Certificate { value, rigor });
    Ok(value)
}

/// Keeps `value` under `key` as proved now, counted with the proofs ([`Certificates::counts`]):
/// for a proof that may find no answer, which [`proved_once`] cannot keep.
pub(crate) fn keep_proved(k: &Kernel, key: ContentId, value: f64) {
    let mut store = lock(k);
    store.proofs += 1;
    store.keep(
        key,
        Certificate {
            value,
            rigor: Rigor::Proved,
        },
    );
}

/// Keeps `value` under `key` as reached by `k` (its rigor), for an answer a stage reached
/// another way than a later stage asks for it (a writer that knows the bound a reader would
/// prove).
pub fn keep(k: &Kernel, key: Option<ContentId>, value: f64) {
    if let Some(key) = key {
        lock(k).keep(
            key,
            Certificate {
                value,
                rigor: Rigor::of(k),
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cert(value: f64, rigor: Rigor) -> Certificate {
        Certificate { value, rigor }
    }

    /// A stated answer never stands for a proof; a proof stands for a statement, and replaces it.
    #[test]
    fn an_answer_is_reused_only_at_its_rigor_or_lower() {
        let mut s = Certificates::default();
        s.keep(7, cert(1.0, Rigor::Stated));
        assert_eq!(s.get(7, Rigor::Stated), Some(1.0));
        assert_eq!(s.get(7, Rigor::Proved), None);
        s.keep(7, cert(2.0, Rigor::Proved));
        assert_eq!(s.get(7, Rigor::Proved), Some(2.0));
        assert_eq!(s.get(7, Rigor::Stated), Some(2.0));
        // a statement never replaces a proof
        s.keep(7, cert(3.0, Rigor::Stated));
        assert_eq!(s.get(7, Rigor::Stated), Some(2.0));
    }

    /// Filling the bounded cache evicts one answer, not all the other proofs.
    #[test]
    fn capacity_preserves_recent_proofs_and_rigor_upgrades_do_not_duplicate_keys() {
        let mut s = Certificates::default();
        for i in 0..MOST_ENTRIES {
            s.keep(i as ContentId, cert(1.0, Rigor::Stated));
        }
        let cap = MOST_ENTRIES as ContentId;
        s.keep(cap - 1, cert(2.0, Rigor::Proved));
        s.keep(cap, cert(3.0, Rigor::Proved));
        assert_eq!(s.len(), MOST_ENTRIES);
        assert_eq!(s.get(0, Rigor::Stated), None);
        assert_eq!(s.get(1, Rigor::Stated), Some(1.0));
        assert_eq!(s.get(cap - 1, Rigor::Proved), Some(2.0));
        assert_eq!(s.get(cap, Rigor::Proved), Some(3.0));
        s.keep(cap + 1, cert(4.0, Rigor::Proved));
        assert_eq!(s.len(), MOST_ENTRIES);
        assert_eq!(s.get(1, Rigor::Stated), None);
        assert_eq!(s.get(2, Rigor::Stated), Some(1.0));
        assert_eq!(s.get(cap - 1, Rigor::Proved), Some(2.0));
    }

    /// Answers written out by one build are read back only by the same build.
    #[test]
    fn answers_are_adopted_only_from_the_same_build() {
        let mut a = Certificates::default();
        a.keep(1, cert(0.5, Rigor::Proved));
        a.keep(2, cert(0.25, Rigor::Stated));
        let written: Vec<_> = a.entries().collect();
        let mut other = Certificates::default();
        other.adopt(written.iter().copied(), false);
        assert!(other.is_empty());
        let mut same = Certificates::default();
        same.adopt(written, true);
        assert_eq!(same.get(1, Rigor::Proved), Some(0.5));
        assert_eq!(same.get(2, Rigor::Proved), None);
    }

    /// A proof runs once per key; a failed proof is not kept and runs again.
    #[test]
    fn a_proof_runs_once_and_a_failure_is_not_kept() {
        let k = Kernel::default();
        let key = key(&k, Proof::OffsetNet, false, |d| {
            d.f64(1.5);
            Some(())
        });
        assert!(key.is_some());
        let mut runs = 0;
        for _ in 0..3 {
            let v = proved_once(&k, key, Rigor::Proved, || {
                runs += 1;
                Ok(0.125)
            })
            .unwrap();
            assert_eq!(v, 0.125);
        }
        assert_eq!(runs, 1);
        let other = super::key(&k, Proof::OffsetNet, false, |d| {
            d.f64(2.5);
            Some(())
        });
        let mut fails = 0;
        for _ in 0..2 {
            let r = proved_once(&k, other, Rigor::Proved, || {
                fails += 1;
                Err(crate::error::SolidError::invalid_input("test", "refused"))
            });
            assert!(r.is_err());
        }
        assert_eq!(fails, 2);
        assert_eq!(lock(&k).counts(), (2, 1));
    }

    /// Two proofs of the same numbers never share an answer.
    #[test]
    fn the_proof_kind_is_part_of_the_key() {
        let k = Kernel::default();
        let w = |d: &mut Digest| {
            d.f64(1.0);
            Some(())
        };
        assert_ne!(
            key(&k, Proof::OffsetNet, false, w),
            key(&k, Proof::ProceduralBlend, false, w)
        );
    }
}
