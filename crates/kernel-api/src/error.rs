//! The application's one error for what a kernel did not do ([`KernelError`]): every kernel's
//! failure reaches the application as one of its kinds, in words the user reads the same
//! whichever kernel ran (`docs/design/kernel-layer.md` §12, step A4). It moved here unchanged
//! from solidcore's adapter, which re-exports it and turns its own causes into it; a stored
//! failing feature keeps only these words and their [`crate::ErrorCode`], so saved designs read
//! back the same.

use cad_refusals::{DatumRefusal, DomeRefusal};

use crate::BackendError;
use crate::fit::{
    BlendFit, largest_blend_fit, largest_fit_note, leading_fit, named_blend_fit, names_largest_fit, stays_on_its_faces_at, trimmed_mm, with_fit_note,
};
use crate::refusals::{CallError, HealFailure, LipRefusal, RepairRefusal};

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum KernelError {
    #[error("invalid input: {0}")]
    Invalid(String),
    /// A stored B-rep number failed the coordinate ceiling check.
    #[error("invalid input: {cause}", cause = solidcore_record::brep::Invalid(BREP_COORDINATE_CEILING))]
    CoordinateCeiling,
    /// The half-space tool would exceed the extrusion builder's allowed reach: the plane is too
    /// far from the body. Callers word it for their command and the design's unit.
    #[error("the plane is out of range")]
    HalfSpaceOutOfRange,
    /// A revolve's profile lies on both sides of the axis: it reaches `past` mm past it, on the
    /// side it reaches less far, near the point `near` of the profile's plane. A caller that knows
    /// the design's unit words it with [`crossing_words`].
    #[error("invalid input: {}", crossing_words_in_mm(*.past, *.near))]
    ProfileCrossesAxis { past: f64, near: [f64; 2] },
    #[error("the operation failed: {0}")]
    Failed(String),
    /// The contact query could not prove whether the bodies meet. Carries the query's bounds in words.
    #[error("the operation failed: {0}")]
    ContactUndecided(String),
    /// Work that stopped before it gave an answer: cancelled, out of fuel or of the work a kernel
    /// allows one call ([`BackendError::OutOfWork`]), or a call made inside another (solidcore's
    /// stops, as its adapter's `ops_failure` reads them). Not a refusal of the input: a caller
    /// passes it on rather than reading it as an answer. The same words as [`KernelError::Failed`]
    /// of the same words, so what a user reads is unchanged.
    #[error("the operation failed: {0}")]
    Stopped(String),
    /// A full check refused a cut at a uniquely identified original target face.
    #[error("the operation failed: {detail}")]
    GrazingCut { detail: String, target_id: usize, face: usize },
    /// A call of the solidcore wrapper that failed, with the wrapper's error kept as the
    /// interface's data (the adapter's `call_error`: its words and its cause): `call` names
    /// the step (`SMLib chamfer: operation`), `error` is what the wrapper gave, and `note` is what
    /// a caller said after it (the tangent chain a blend cannot end at, a hint), empty where none
    /// did. The same words as [`KernelError::Failed`] of `{call}: {error}{note}`, so a caller
    /// reads the cause from `error`'s fields and never from the words.
    #[error("the operation failed: {}", wrapper_words(.call, .error, .note))]
    Wrapper { call: String, error: CallError, note: String },
    /// A blend or other size too large for the geometry around it (a smaller size may work).
    #[error("the operation failed: {0}")]
    TooLarge(String),
    /// A sheet loft whose strip between curve `curve` of section `section` and the same curve of
    /// the section after it has no area: the two lie on one straight line, so the skin through
    /// them is a line, not a surface (both counted from 0). With `column`, the skin is of a degree
    /// above 1 and passes through that curve of every section, so the whole column lies on the
    /// line (`section` is 0 then). Shown like any feature that isn't supported yet; a caller with
    /// another construction may build it that way.
    #[error("the operation failed: {}", strip_words(*.section, *.curve, *.column))]
    DegenerateStrip { section: usize, curve: usize, column: bool },
    /// The vendored kernel panicked; the model is unchanged.
    #[error("kernel internal error: {0}")]
    Internal(String),
    /// A lip's band that leaves no sound face beside it.
    #[error("the operation failed: raising a band: {0}")]
    Lip(#[from] LipRefusal),
    /// A repair that has nothing it can do: the part needs none, or SMLib's check fails it for
    /// what the repair does not fix.
    #[error("the operation failed: {0}")]
    Repair(#[from] RepairRefusal),
    /// A heal of a part's tolerance-scale defects that gave no answer: stopped, or it could not
    /// run (solidcore's `heal_tolerance_defects`).
    #[error("the operation failed: {0}")]
    Heal(#[from] HealFailure),
    /// A dome the face or the height cannot take.
    #[error("the operation failed: {0}")]
    Dome(#[from] DomeRefusal),
    /// An offset (`op`: a thicken, a shell, an offset) whose wall is thicker than a face curves,
    /// so the face's offset would fold: SMLib's refusal from solidcore's one construction, with the
    /// face's least radius of curvature on that side (the kernel's largest wall; the words name it
    /// as a bound the wall must be under, not as a wall that builds) and a point where the fold
    /// is proved, where the kernel names them. The same words as an invalid input.
    #[error("invalid input: {}", fold_words(.op, .largest, .at))]
    WallFolds { op: String, largest: Option<f64>, at: Option<[f64; 3]> },
    /// A datum construction the inputs do not allow (parallel planes, a curve that is not a
    /// circle, ...), as solidcore-ops states it: the caller words it for the construct asked.
    #[error("invalid input: {0}")]
    Datum(DatumRefusal),
    /// An operation the route sends to another kernel (`kernel`) that it did not make (`why`:
    /// it does not take it, failed, or an operand is not its body), refused because the run
    /// asks for no fallback to solidcore (`SOLIDCRAFT_KERNEL_FALLBACK=refuse`, a measurement).
    #[error("the operation failed: {op}: the kernel {kernel} {why}, and this run takes no fallback to solidcore")]
    Refused { op: String, kernel: String, why: String },
}

/// The words of [`KernelError::DegenerateStrip`] after "the operation failed: ".
pub fn strip_words(section: usize, curve: usize, column: bool) -> String {
    // A skin through three or more sections passes through the whole column.
    let which = if column {
        format!("curve {} of every section", curve.saturating_add(1))
    } else {
        format!("curve {} of sections {} and {}", curve.saturating_add(1), section.saturating_add(1), section.saturating_add(2))
    };
    format!("not supported yet: a loft strip with no area: {which} lies on one straight line")
}

/// The words of [`KernelError::ProfileCrossesAxis`] after "invalid input: ", each length written by
/// `show`: a length in mm as its number and its unit. A distance too small to show in six decimals
/// of a millimetre is said to be under the least one that does, not 0.
pub fn crossing_words(past: f64, near: [f64; 2], show: &dyn Fn(f64) -> (String, String)) -> String {
    const LEAST: f64 = 1e-6;
    let (under, shown) = if past < LEAST { ("under ", LEAST) } else { ("", past) };
    let (length, unit) = show(shown);
    let [x, y] = near.map(|v| show(if v.abs() < LEAST / 2.0 { 0.0 } else { v }).0);
    format!("the profile crosses the revolve axis: it reaches {under}{length} {unit} past it, near ({x}, {y})")
}

/// [`crossing_words`] in millimetres.
fn crossing_words_in_mm(past: f64, near: [f64; 2]) -> String {
    crossing_words(past, near, &|v| (trimmed_mm(v), "mm".to_string()))
}

/// An order the kernels do not build (`Continuity::built_by`) is invalid input.
impl From<crate::NotBuilt> for KernelError {
    fn from(e: crate::NotBuilt) -> Self {
        KernelError::Invalid(e.0)
    }
}

/// The words of [`KernelError::WallFolds`] after "invalid input: ". A largest wall that rounds
/// to 0 mm is a crease or a point where the face has no radius to speak of on that side (two
/// control points that coincide make one): no wall works there, which the words say instead.
pub fn fold_words(op: &str, largest: &Option<f64>, at: &Option<[f64; 3]>) -> String {
    let mm = trimmed_mm;
    let place = at.map(|[x, y, z]| format!(" at ({}, {}, {})", mm(x), mm(y), mm(z))).unwrap_or_default();
    match largest {
        Some(w) if mm(*w) == "0" => format!(
            "{op}: the face comes to a sharp crease or point{place}, where it curves with a radius under 0.000001 mm on that side, so the face's offset would fold there at any wall on that side (control points that coincide make such a crease); make the face smooth there by moving those control points apart"
        ),
        Some(w) => format!(
            "{op}: the wall is thicker than the face curves{place}, so the face's offset would fold there; on that side the wall must be thinner than {} mm",
            mm(fold_wall_bound(*w))
        ),
        None => format!("{op}: the wall is thicker than a face curves{place}, so the face's offset would fold there"),
    }
}

/// The bound a fold refusal names for a face whose least radius of curvature on the wall's side
/// is `radius` (the kernel's largest wall): a wall must be thinner than the radius, since a wall
/// of the radius or more folds or collapses the face's offset there (#20781). It is a bound, not
/// a wall that builds: under it the face's offset does not fold, and the rest of the offset is
/// still to be built. Rounded UP to a hundredth of a millimetre (to two significant figures under
/// 0.1 mm), so that "thinner than" stays true of the radius itself: the least multiple of that
/// step at or above `radius`. 0.668634 names 0.67, 0.25 names 0.25.
pub fn fold_wall_bound(radius: f64) -> f64 {
    if !(radius.is_finite() && radius > 0.0) {
        return radius;
    }
    // the step in micrometres: 10 from 0.1 mm up, else a tenth of the radius's leading digit
    let um = radius * 1000.0;
    let step = if radius >= 0.1 { 10.0 } else { cad_geom::det::powf(10.0, cad_geom::det::log10(um).floor() - 1.0) };
    (um / step).ceil() * step / 1000.0
}

/// The words of [`KernelError::Wrapper`] after "the operation failed: ".
pub fn wrapper_words(call: &str, error: &CallError, note: &str) -> String {
    format!("{call}: {error}{note}")
}

/// A kernel step's answer, or why the kernel did not give it.
pub type Result<T> = std::result::Result<T, KernelError>;

/// The record check's words for a stored number not finite or past the coordinate ceiling
/// ([`KernelError::CoordinateCeiling`]).
pub const BREP_COORDINATE_CEILING: &str = "non-finite or excessive coordinate";

impl KernelError {
    /// The words after "the operation failed: " of the operation's failure:
    /// [`KernelError::Failed`]'s, [`KernelError::Stopped`]'s, [`KernelError::GrazingCut`]'s, or a failed call of
    /// the solidcore wrapper's ([`KernelError::Wrapper`]). `None` for any other error.
    pub fn failed_words(&self) -> Option<String> {
        match self {
            KernelError::Failed(m) | KernelError::Stopped(m) | KernelError::GrazingCut { detail: m, .. } => Some(m.clone()),
            KernelError::Wrapper { call, error, note } => Some(wrapper_words(call, error, note)),
            _ => None,
        }
    }

    /// The operation's failure ([`KernelError::Failed`], [`KernelError::GrazingCut`], [`KernelError::Wrapper`]) with `words`
    /// said after its own; a failed wrapper call keeps its error whole. Any other error as it is.
    #[must_use]
    pub fn failed_and(self, words: &str) -> KernelError {
        match self {
            KernelError::Failed(m) => KernelError::Failed(m + words),
            KernelError::Stopped(m) => KernelError::Stopped(m + words),
            KernelError::GrazingCut { detail, target_id, face } => KernelError::GrazingCut { detail: detail + words, target_id, face },
            KernelError::Wrapper { call, error, note } => KernelError::Wrapper { call, error, note: note + words },
            e => e,
        }
    }

    /// Whether this is a call of the solidcore wrapper ([`KernelError::Wrapper`]) whose operation
    /// failed without a size or input to change ([`CallError::operation_failed`]), as the
    /// adapter's `call_error` read it from the wrapper's error.
    pub fn wrapper_operation_failed(&self) -> bool {
        matches!(self, KernelError::Wrapper { error, .. } if error.operation_failed)
    }

    /// The largest fitting size in mm named by a [`KernelError::TooLarge`] refusal, if any. A size at
    /// which the blend only stays on its faces is not one: larger ones may build
    /// ([`crate::fit::stays_on_its_faces_at`]).
    pub fn largest_fit(&self) -> Option<f64> {
        match self {
            KernelError::TooLarge(why) => leading_fit(why),
            _ => None,
        }
    }

    /// The typed largest fitting size named by a [`KernelError::TooLarge`] refusal, if any
    /// ([`Self::largest_fit`]).
    pub fn blend_fit(&self) -> Option<BlendFit> {
        match self {
            KernelError::TooLarge(why) => largest_blend_fit(why),
            _ => None,
        }
    }
}

/// The application's error, sorted into the interface's kinds. A message keeps its words.
impl From<KernelError> for BackendError {
    fn from(e: KernelError) -> BackendError {
        match e {
            KernelError::Invalid(m) => BackendError::Invalid(m),
            e @ KernelError::HalfSpaceOutOfRange => BackendError::Invalid(e.to_string()),
            KernelError::ProfileCrossesAxis { past, near } => BackendError::Invalid(crossing_words_in_mm(past, near)),
            // The same words the record check gave before this had its own variant.
            KernelError::CoordinateCeiling => BackendError::Invalid(solidcore_record::brep::Invalid(BREP_COORDINATE_CEILING).to_string()),
            KernelError::TooLarge(why) => {
                let largest = leading_fit(&why);
                BackendError::TooLarge { why, largest }
            }
            KernelError::Internal(m) => BackendError::Internal(m),
            KernelError::Failed(m) | KernelError::GrazingCut { detail: m, .. } => BackendError::Failed(m),
            KernelError::ContactUndecided(m) => BackendError::ContactUndecided(m),
            // The interface's `Cancelled` names an operation, not these words: a stop crossing
            // back keeps its words as a failure.
            KernelError::Stopped(m) => BackendError::Failed(m),
            KernelError::Wrapper { call, error, note } => BackendError::Failed(wrapper_words(&call, &error, &note)),
            // The words after "the operation failed: ", so the way back reads the same.
            KernelError::Lip(r) => BackendError::Failed(format!("raising a band: {r}")),
            KernelError::Repair(r) => BackendError::Failed(r.to_string()),
            KernelError::Heal(h) => BackendError::Failed(h.to_string()),
            KernelError::Dome(r) => BackendError::Failed(r.to_string()),
            KernelError::WallFolds { op, largest, at } => BackendError::Invalid(fold_words(&op, &largest, &at)),
            KernelError::Datum(r) => BackendError::Invalid(r.to_string()),
            KernelError::DegenerateStrip { section, curve, column } => BackendError::Failed(strip_words(section, curve, column)),
            KernelError::Refused { op, kernel, why } => {
                BackendError::Failed(format!("{op}: the kernel {kernel} {why}, and this run takes no fallback to solidcore"))
            }
        }
    }
}

/// Another kernel's failure as the application's error: what the user reads.
impl From<BackendError> for KernelError {
    fn from(e: BackendError) -> KernelError {
        let sized = |why: String, size: &str, largest: f64| {
            // The size at which the blend only stays on its faces is no largest: the one the
            // kernel gives beside it takes its place (#36093 review).
            if stays_on_its_faces_at(&why).is_some() {
                let named = match named_blend_fit(&why) {
                    Some(BlendFit::Distance(_)) => "distance",
                    Some(BlendFit::Chord(_)) => "chord width",
                    _ => "radius",
                };
                return KernelError::TooLarge(with_fit_note(&why, named, largest));
            }
            let named = names_largest_fit(&why);
            KernelError::TooLarge(if named { why } else { format!("{why}; {}", largest_fit_note(size, largest)) })
        };
        let usable = |largest: Option<f64>| largest.filter(|size| size.is_finite() && *size > 0.0);
        match e.into_kind() {
            BackendError::Invalid(m) => KernelError::Invalid(m),
            BackendError::TooLarge { why, largest } => match usable(largest) {
                Some(largest) => sized(why, "radius", largest),
                None => KernelError::TooLarge(why),
            },
            // With a size that builds a smaller one may work, which is what `TooLarge` says.
            BackendError::NoRoom { why, largest } => match usable(largest) {
                Some(largest) => sized(why, "size", largest),
                None => KernelError::Failed(why),
            },
            BackendError::Internal(m) => KernelError::Internal(m),
            BackendError::ContactUndecided(m) => KernelError::ContactUndecided(m),
            // A stop, not the kernel's answer about the input; the same words as a failure's.
            e @ BackendError::Cancelled(_) => KernelError::Stopped(e.to_string()),
            // Nor is a call that ran out of work: it says nothing of the input either.
            e @ BackendError::OutOfWork { .. } => KernelError::Stopped(e.to_string()),
            e @ (BackendError::Unsupported(_) | BackendError::Fault(_)) => KernelError::Failed(e.to_string()),
            BackendError::Numerical(m) | BackendError::InvalidResult(m) | BackendError::Failed(m) | BackendError::Exchange(m) => {
                KernelError::Failed(m)
            }
            // `into_kind` took the place off.
            e @ BackendError::Located { .. } => KernelError::Failed(e.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A failure with a place reads as the same failure without one: its words, its kind and the
    /// size it names. `NoRoom` keeps its size too, as a size that may work; without one it fails.
    #[test]
    fn a_place_changes_no_kind_and_no_size() {
        let at = |edge| crate::Place { on: crate::PlaceOn::Operand(0), point: None, edge: Some(edge), face: None };
        let located = |error: BackendError, at| BackendError::Located { error: Box::new(error), at };
        let too_large = BackendError::TooLarge { why: "the round leaves the face".into(), largest: Some(2.5) };
        let no_room = |largest| BackendError::NoRoom { why: "the walls touch".into(), largest };
        for error in
            [too_large.clone(), no_room(Some(2.0)), no_room(None), BackendError::Cancelled("shell".into()), BackendError::Failed("no".into())]
        {
            let placed = located(located(error.clone(), vec![at(3), at(4)]), vec![]);
            assert_eq!((placed.kind(), placed.to_string()), (&error, error.to_string()));
            assert_eq!(placed.places(), [at(3), at(4)]);
            assert_eq!(KernelError::from(placed), KernelError::from(error));
        }
        assert_eq!(KernelError::from(located(too_large, vec![at(3)])).largest_fit(), Some(2.5));
        let sized = KernelError::from(no_room(Some(2.0)));
        assert_eq!(sized, KernelError::TooLarge("the walls touch; the largest size that fits is 2 mm".into()));
        assert_eq!(sized.largest_fit(), Some(2.0));
        assert_eq!(KernelError::from(no_room(None)), KernelError::Failed("the walls touch".into()));
        assert_eq!(at(3).to_string(), "edge 3 of operand 0");
    }

    /// A fault says that it is the kernel's and what failed, also with a place. A call out of work is a
    /// stop, no answer about the input: its words name the limit, and only a fillet or chamfer is told
    /// to take fewer edges.
    #[test]
    fn a_fault_and_a_call_out_of_work_say_what_they_are() {
        let fault = BackendError::Fault("the round's corner did not close".into());
        let words = "the operation failed: a fault in the kernel: the round's corner did not close";
        assert_eq!(KernelError::from(fault.clone()).to_string(), words);
        let placed = BackendError::Located { error: Box::new(fault.clone()), at: vec![] };
        assert_eq!((placed.kind(), KernelError::from(placed.clone()).to_string()), (&fault, words.to_owned()));

        let out = |op| KernelError::from(BackendError::OutOfWork { op, allowed: 1 << 27 });
        let limit = "needs more work than the kernel allows one operation (the limit is 134217728 units)";
        for (op, words) in [
            (crate::OpKind::Fillet, format!("the fillet {limit}. Try fewer edges in one fillet")),
            (crate::OpKind::Chamfer, format!("the chamfer {limit}. Try fewer edges in one chamfer")),
            (crate::OpKind::Shell, format!("the shell {limit}")),
            (crate::OpKind::OffsetFaces, format!("this operation {limit}")),
        ] {
            assert_eq!(out(op), KernelError::Stopped(words));
        }
        for op in crate::OpKind::ALL {
            let words = out(*op).to_string();
            let edges = matches!(op, crate::OpKind::Fillet | crate::OpKind::Chamfer);
            assert!(words.contains("134217728") && words.contains("fewer edges") == edges, "{op:?}: {words}");
        }
    }

    /// Every kind's words, byte for byte as solidcore's adapter gave them before the error moved
    /// here: what a user reads, and what a stored failing feature keeps.
    #[test]
    fn every_kind_keeps_its_words() {
        let call = CallError { words: "SMLib status 1001".into(), operation_failed: true, offset: None, face: None };
        let words = |e: KernelError| e.to_string();
        assert_eq!(words(KernelError::Invalid("an open profile".into())), "invalid input: an open profile");
        assert_eq!(words(KernelError::CoordinateCeiling), "invalid input: portable B-rep: non-finite or excessive coordinate");
        let crossing = KernelError::ProfileCrossesAxis { past: 3.0, near: [-3.0, 0.0] };
        assert_eq!(words(crossing.clone()), "invalid input: the profile crosses the revolve axis: it reaches 3 mm past it, near (-3, 0)");
        assert_eq!(words(BackendError::from(crossing.clone()).into()), words(crossing));
        assert_eq!(words(KernelError::Failed("no section".into())), "the operation failed: no section");
        assert_eq!(words(KernelError::Stopped("walls: cancelled".into())), "the operation failed: walls: cancelled");
        let cancelled = KernelError::from(BackendError::Cancelled("shell".into()));
        assert_eq!(cancelled, KernelError::Stopped("shell cancelled".into()), "a kernel's stop is a stop, not a failure");
        assert_eq!(words(cancelled), "the operation failed: shell cancelled");
        let wrapper = KernelError::Wrapper { call: "SMLib chamfer: operation".into(), error: call.clone(), note: "; try a smaller size".into() };
        assert_eq!(words(wrapper.clone()), "the operation failed: SMLib chamfer: operation: SMLib status 1001; try a smaller size");
        assert_eq!(words(KernelError::TooLarge("the round leaves the face".into())), "the operation failed: the round leaves the face");
        assert_eq!(words(KernelError::Internal("index out of bounds".into())), "kernel internal error: index out of bounds");
        assert_eq!(
            words(LipRefusal::BandFillsRim.into()),
            "the operation failed: raising a band: the band is as wide as the rim, so no face is left beside it"
        );
        assert_eq!(
            words(RepairRefusal::NothingToRepair.into()),
            "the operation failed: nothing to repair: SMLib takes the part, its check passes and it has no gaps or holes"
        );
        assert_eq!(words(HealFailure::Stopped.into()), "the operation failed: the heal was stopped");
        assert_eq!(words(DomeRefusal::Holes.into()), "the operation failed: the face has holes, and a dome takes one outline");
        assert_eq!(words(KernelError::Datum(DatumRefusal::ParallelPlanes)), "invalid input: the planes are parallel");
        let fold = |largest, at| words(KernelError::WallFolds { op: "shell".into(), largest, at });
        assert_eq!(
            fold(Some(2.5), Some([1.0, 0.25, -3.0])),
            "invalid input: shell: the wall is thicker than the face curves at (1, 0.25, -3), so the face's offset would fold there; on that side the wall must be thinner than 2.5 mm"
        );
        assert_eq!(
            fold(Some(1e-9), None),
            "invalid input: shell: the face comes to a sharp crease or point, where it curves with a radius under 0.000001 mm on that side, so the face's offset would fold there at any wall on that side (control points that coincide make such a crease); make the face smooth there by moving those control points apart"
        );
        assert_eq!(fold(None, None), "invalid input: shell: the wall is thicker than a face curves, so the face's offset would fold there");
        assert_eq!(
            words(KernelError::Refused { op: "fillet".into(), kernel: "probe".into(), why: "does not take it".into() }),
            "the operation failed: fillet: the kernel probe does not take it, and this run takes no fallback to solidcore"
        );

        // The readers.
        assert_eq!(wrapper.failed_words().as_deref(), Some("SMLib chamfer: operation: SMLib status 1001; try a smaller size"));
        assert!(wrapper.wrapper_operation_failed());
        assert_eq!(KernelError::Failed("a".into()).failed_and("b"), KernelError::Failed("ab".into()));
        let stop = KernelError::Stopped("walls: cancelled".into());
        assert_eq!(stop.failed_words().as_deref(), Some("walls: cancelled"));
        assert_eq!(stop.clone().failed_and("; b"), KernelError::Stopped("walls: cancelled; b".into()));
        assert_eq!(BackendError::from(stop), BackendError::Failed("walls: cancelled".into()));
        let cut = KernelError::GrazingCut { detail: "Bad CurveCusp".into(), target_id: 11, face: 2 };
        assert_eq!(cut.failed_words().as_deref(), Some("Bad CurveCusp"));
        assert_eq!(BackendError::from(cut.clone()), BackendError::Failed("Bad CurveCusp".into()));
        assert_eq!(cut.failed_and("; hint"), KernelError::GrazingCut { detail: "Bad CurveCusp; hint".into(), target_id: 11, face: 2 });
        let sized = KernelError::TooLarge(format!("the round leaves the face; {}", largest_fit_note("radius", 3.0)));
        assert_eq!((sized.largest_fit(), sized.blend_fit()), (Some(3.0), Some(BlendFit::Radius(3.0))));
    }

    /// #36093 review: a size at which the blend only stays on its faces is not read as the largest
    /// that fits, here or across the interface, and its words come back whole.
    #[test]
    fn a_size_that_stays_on_its_faces_is_not_the_largest_that_fits() {
        let note = crate::fit::on_its_faces(crate::fit::built_fit_note("radius", 0.29));
        let stays = KernelError::TooLarge(format!("the round runs past its faces; {note}"));
        assert_eq!((stays.largest_fit(), stays.blend_fit()), (None, None));
        let sent = BackendError::from(stays.clone());
        assert!(matches!(&sent, BackendError::TooLarge { largest: None, .. }), "{sent:?}");
        assert_eq!(KernelError::from(sent), stays);
    }

    /// #36093 review: a largest size a kernel gives beside such a refusal is not lost to the size the
    /// words name: it takes that size's place, as a radius or a distance as the words have it, and
    /// goes back as the largest.
    #[test]
    fn a_largest_size_given_beside_one_that_stays_on_its_faces_is_kept() {
        for size in ["radius", "distance"] {
            let note = crate::fit::on_its_faces(crate::fit::built_fit_note(size, 0.29));
            let sent = BackendError::TooLarge { why: format!("the blend runs past its faces; {note}"), largest: Some(3.5) };
            let read = KernelError::from(sent);
            assert_eq!(read, KernelError::TooLarge(format!("the blend runs past its faces; the largest {size} that fits is 3.5 mm")));
            assert!(matches!(BackendError::from(read), BackendError::TooLarge { largest: Some(3.5), .. }));
        }
    }

    /// The way to the interface's kinds and back keeps the words a user reads.
    #[test]
    fn to_backend_error_and_back() {
        let sized = KernelError::TooLarge(format!("too wide; {}", largest_fit_note("radius", 3.0)));
        assert_eq!(
            BackendError::from(sized.clone()),
            BackendError::TooLarge { why: sized.to_string()["the operation failed: ".len()..].to_owned(), largest: Some(3.0) }
        );
        assert_eq!(KernelError::from(BackendError::from(sized.clone())), sized);
        let bare = BackendError::TooLarge { why: "too wide".into(), largest: Some(2.0) };
        assert_eq!(KernelError::from(bare), KernelError::TooLarge("too wide; the largest radius that fits is 2 mm".into()));
        assert_eq!(
            BackendError::from(KernelError::CoordinateCeiling),
            BackendError::Invalid("portable B-rep: non-finite or excessive coordinate".into())
        );
    }
}
