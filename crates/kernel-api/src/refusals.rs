//! Typed refusals of solidcore's adapter that the application reads by their variants, with their
//! words: a lip's band ([`LipRefusal`]), a repair with nothing to do ([`RepairRefusal`], with the
//! check's failure it names, [`CheckFailure`]) and a heal that gave no answer ([`HealFailure`]).
//! They are the interface's, so a build without a kernel has the same types and words; the
//! adapter makes them from its kernel's own answers. A dome's refusal ([`DomeRefusal`]) and the
//! shape asked for ([`DomeShape`]) are `cad-refusals`', re-exported here.

pub use cad_refusals::{DomeRefusal, DomeShape};

use crate::KernelError;

/// Why an emboss on a freeform face has no slab of only the part of the face under its profiles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoCroppedSlab {
    /// A piece of the face under the profiles reaches a pole, where the face cannot be offset.
    Pole,
    /// The pick is as near two sides of the body under a profile.
    TwoSides,
    /// No piece of the face was found under the profiles, or no slab came of those found.
    NoPiece,
}

/// Why a band cannot be raised where it would leave no sound face beside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum LipRefusal {
    /// The band is as wide as the rim (to within the model's tolerance): no face would be left.
    #[error("the band is as wide as the rim, so no face is left beside it")]
    BandFillsRim,
    /// The band's far edge crosses the rim's other edge in some places only.
    #[error("the band's far edge crosses the rim's other edge in part, so the face left beside it has no single side")]
    BandCrossesRim,
    /// The band's far edge crosses itself, where the face is narrower than twice the band.
    #[error("the band's far edge crosses itself where the face is narrower than twice the band")]
    BandCrossesItself,
    /// A rim edge of a curve the band cannot follow, such as the ellipse a tilted cut leaves.
    #[error("not supported yet: a rim edge that is {0}; a lip follows only lines and arcs")]
    RimCurve(&'static str),
}

/// What SMLib's check failed in a body: how many tests failed, and each test that failed, where
/// the check reports it (its site: the test's number and name, and the kind of entity it failed
/// on), with how many times. Shown in a line ([`std::fmt::Display`]): `3 failed tests: SmEdge::Test
/// #7 Bad Edge Length: less than edge tolerance (×2); SmLoop::Test #2 Bad Loop Orient`, in the
/// order the check first reported them. Each failure's own values stay in the check's text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckFailure {
    /// Failed tests, as the check counts them.
    pub failures: usize,
    /// The tests that failed, each once, in the order the check first reported them.
    pub tests: Vec<FailedTest>,
}

/// One test SMLib's check failed: its site in the check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FailedTest {
    /// The test as the check names it (`SmEdge::Test #7 Bad Edge Length: less than edge
    /// tolerance`), without the values of each failure.
    pub name: String,
    /// The test's number (`7`), when the check gives one.
    pub number: Option<u32>,
    /// The kinds of entity it failed on (`SmVertex`), each once, when the check names them.
    pub owners: Vec<String>,
    /// The edges it failed on, each once, in the order the check first reported them, by the
    /// index of the edge in the checked body's edge arena (`EdgeId::index`): the check's `[edge N]`.
    pub edges: Vec<u32>,
    /// How many times it failed.
    pub times: usize,
}

/// The edges a failed test's line names before it says how many more.
const EDGES_SHOWN: usize = 8;

impl std::fmt::Display for CheckFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = if self.failures == 1 { "" } else { "s" };
        write!(f, "{} failed test{s}: ", self.failures)?;
        for (i, t) in self.tests.iter().enumerate() {
            let sep = if i == 0 { "" } else { "; " };
            if t.times > 1 {
                write!(f, "{sep}{} (×{})", t.name, t.times)?
            } else {
                write!(f, "{sep}{}", t.name)?
            }
            if !t.edges.is_empty() {
                let shown: Vec<String> = t.edges.iter().take(EDGES_SHOWN).map(u32::to_string).collect();
                write!(f, " on edge{} {}", if t.edges.len() == 1 { "" } else { "s" }, shown.join(", "))?;
                if t.edges.len() > EDGES_SHOWN {
                    write!(f, " and {} more", t.edges.len() - EDGES_SHOWN)?;
                }
            }
        }
        Ok(())
    }
}

fn loose_face_numbers(faces: &[usize]) -> String {
    match faces {
        [] => String::new(),
        [face] => format!(" (face {} before patching)", face.saturating_add(1)),
        _ => format!(" (faces before patching: {})", faces.iter().map(|f| f.saturating_add(1).to_string()).collect::<Vec<_>>().join(", ")),
    }
}

/// Why Repair Part cannot make a usable part (the application error's `Repair`).
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum RepairRefusal {
    /// Patches would only double loose flat sheets, and nothing else of the part would be repaired:
    /// their faces as the part given to the repair numbers them (zero-based), those of them it can
    /// tell.
    #[error("Patch holes would double a loose sheet{}. It encloses no volume. The part is unchanged.", loose_face_numbers(.faces))]
    LooseFaces { faces: Vec<usize> },
    /// The check passes: the part needs no repair.
    #[error("nothing to repair: SMLib takes the part, its check passes and it has no gaps or holes")]
    NothingToRepair,
    /// The check fails the part, at the tests it names, for nothing the repair fixes.
    #[error("SMLib's check fails the part, and none of it is what the repair fixes (faces SMLib refuses, gaps, holes): {0}")]
    CheckFails(CheckFailure),
    /// The check fails the part only at face loops (one that runs the wrong way or encloses no
    /// area), and none of them can be fixed without moving geometry.
    #[error(
        "SMLib's check fails the part at face loops that run the wrong way or enclose no area, and the repair cannot fix them without changing the shape: {0}. Delete the faces with those loops and repair again with holes patched, or export the part again from the program that made it"
    )]
    LoopsLeft(CheckFailure),
    /// The check fails the part and the bad-gap repair could not cover the bad gaps.
    #[error(
        "SMLib's check fails the part ({check}), and the bad-gap repair could not cover it: {}",
        .refused.join("; ")
    )]
    GapRepairRefused { check: CheckFailure, refused: Vec<String> },
    /// The check fails the part, and edges whose own curve is at fault could not be put back where
    /// their faces meet, or slits of no width not closed: where each is, and why.
    #[error(
        "SMLib's check fails the part ({check}), and these faults could not be repaired: {}",
        .left.join("; ")
    )]
    EdgesLeft { check: CheckFailure, left: Vec<String> },
}

/// Why a heal of a part's tolerance-scale defects gave no answer (the application error's `Heal`). Either way the body
/// stands as it was: a heal that did not finish says nothing about the body.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum HealFailure {
    /// The token over this thread's work (the kernel's stop) stopped it.
    #[error("the heal was stopped")]
    Stopped,
    /// The heal, or the check it runs, failed, and this is why.
    #[error("the heal could not run: {0}")]
    CouldNotRun(String),
}

/// A failed call of a kernel's own library, kept as data (the application error's `Wrapper`):
/// the words it gave, whether it failed the operation without naming a size or input to change,
/// and why an offset of faces (a draft, a shell) was refused, where the library says. A caller
/// reads the cause from `operation_failed` and `offset`, never from the words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallError {
    /// The library's words for the failure, as it gave them.
    pub words: String,
    /// The library failed the operation and named no size or input to change, so a smaller size
    /// may build.
    pub operation_failed: bool,
    /// Why an offset of faces was refused, where the library names one of these causes.
    pub offset: Option<OffsetCause>,
    /// The face of the body the call was made on that the refusal names, by its index among the
    /// body's record faces, where the library names one and the adapter can tell which it is.
    /// A `u32`, not a `usize`, so that every error carrying a `KernelError` stays as small as it
    /// was before this field (clippy's `result_large_err`, at 128 bytes, on a weld's refusal).
    pub face: Option<u32>,
}

/// Why the kernel refused to move faces (a draft, a shell, an offset of faces), for a caller
/// that advises by the cause: each is one of the kernel's own refusals, whatever its words.
/// More get names of their own, so match it with a wildcard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum OffsetCause {
    /// A face closes to nothing between the faces beside it as they move.
    FaceCloses,
    /// An edge closes to nothing: a vertex moves onto or past the edge's other end.
    EdgeVanishes,
    /// The moved faces' loops cross in a way the kernel does not resolve.
    LoopsCross,
    /// A gap in the moved faces' loops cannot be bridged within tolerance.
    LoopGap,
    /// The body built fails the kernel's check where its input did not.
    FailsCheck,
    /// The body built is not a manifold solid, as its input was.
    NotManifold,
}

impl std::fmt::Display for CallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.words)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check() -> CheckFailure {
        CheckFailure {
            failures: 3,
            tests: vec![
                FailedTest {
                    name: "SmEdge::Test #7 Bad Edge Length".into(),
                    number: Some(7),
                    owners: vec!["SmEdge".into()],
                    edges: Vec::new(),
                    times: 2,
                },
                FailedTest { name: "SmLoop::Test #2 Bad Loop Orient".into(), number: Some(2), owners: Vec::new(), edges: Vec::new(), times: 1 },
            ],
        }
    }

    /// The words of every refusal here, pinned byte for byte: they moved from solidcore's adapter
    /// unchanged, and a failing feature's saved outcome keeps them.
    #[test]
    fn every_refusal_keeps_its_words() {
        let words: [(String, &str); 12] = [
            (LipRefusal::BandFillsRim.to_string(), "the band is as wide as the rim, so no face is left beside it"),
            (
                LipRefusal::BandCrossesRim.to_string(),
                "the band's far edge crosses the rim's other edge in part, so the face left beside it has no single side",
            ),
            (LipRefusal::BandCrossesItself.to_string(), "the band's far edge crosses itself where the face is narrower than twice the band"),
            (LipRefusal::RimCurve("an ellipse").to_string(), "not supported yet: a rim edge that is an ellipse; a lip follows only lines and arcs"),
            (check().to_string(), "3 failed tests: SmEdge::Test #7 Bad Edge Length (×2); SmLoop::Test #2 Bad Loop Orient"),
            (CheckFailure { failures: 1, tests: Vec::new() }.to_string(), "1 failed test: "),
            (RepairRefusal::NothingToRepair.to_string(), "nothing to repair: SMLib takes the part, its check passes and it has no gaps or holes"),
            (
                RepairRefusal::CheckFails(check()).to_string(),
                "SMLib's check fails the part, and none of it is what the repair fixes (faces SMLib refuses, gaps, holes): 3 failed tests: SmEdge::Test #7 Bad Edge Length (×2); SmLoop::Test #2 Bad Loop Orient",
            ),
            (
                RepairRefusal::LoopsLeft(CheckFailure {
                    failures: 2,
                    tests: vec![
                        FailedTest {
                            name: "SmTrimmingTools::Test #3 Loop Orientation".into(),
                            number: Some(3),
                            owners: Vec::new(),
                            edges: Vec::new(),
                            times: 1,
                        },
                        FailedTest {
                            name: "SmTrimmingTools::Test #4 Loop Orientation".into(),
                            number: Some(4),
                            owners: Vec::new(),
                            edges: Vec::new(),
                            times: 1,
                        },
                    ],
                })
                .to_string(),
                "SMLib's check fails the part at face loops that run the wrong way or enclose no area, and the repair cannot fix them without changing the shape: 2 failed tests: SmTrimmingTools::Test #3 Loop Orientation; SmTrimmingTools::Test #4 Loop Orientation. Delete the faces with those loops and repair again with holes patched, or export the part again from the program that made it",
            ),
            (
                RepairRefusal::GapRepairRefused { check: check(), refused: vec!["gap 1".into(), "gap 2".into()] }.to_string(),
                "SMLib's check fails the part (3 failed tests: SmEdge::Test #7 Bad Edge Length (×2); SmLoop::Test #2 Bad Loop Orient), and the bad-gap repair could not cover it: gap 1; gap 2",
            ),
            (HealFailure::Stopped.to_string(), "the heal was stopped"),
            (HealFailure::CouldNotRun("the check panicked".into()).to_string(), "the heal could not run: the check panicked"),
        ];
        for (said, text) in words {
            assert_eq!(said, text);
        }
    }
}

/// What SMLib's check of a body found (the adapter's `failing_check`): it passed,
/// it failed, or it did not run on the body at all. A check that did not run says nothing for
/// or against the body: a step that keeps a result only once its check passes takes
/// [`Checked::NotChecked`] as not verified ([`Checked::gate`]), and what reports the check says
/// "not checked" (or "not applicable"), never "valid".
#[derive(Clone, Debug, PartialEq)]
pub enum Checked {
    /// The check ran and passed.
    Passed,
    /// The check ran and failed: what it found.
    Failed(CheckFailure),
    /// The check did not run on the body: why.
    NotChecked(NotChecked),
}

/// Why SMLib's check did not run on a body ([`Checked::NotChecked`]).
#[derive(Clone, Debug, PartialEq)]
pub enum NotChecked {
    /// A mesh body: SMLib's check is of a B-rep, and does not apply.
    Mesh,
    /// SMLib refuses the body outright (the adapter's `Body::smlib_refusal`): why, as it words it. The body
    /// may still be a valid solidcore body that SMLib cannot take.
    Refused(String),
}

impl std::fmt::Display for NotChecked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NotChecked::Mesh => write!(f, "not applicable: a mesh body has no B-rep for SMLib's check"),
            NotChecked::Refused(why) => write!(f, "not checked: SMLib refuses the body ({why})"),
        }
    }
}

impl std::fmt::Display for Checked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Checked::Passed => write!(f, "SMLib's check passes it"),
            Checked::Failed(failure) => write!(f, "SMLib's check fails it: {failure}"),
            Checked::NotChecked(why) => write!(f, "{why}"),
        }
    }
}

impl Checked {
    /// The check's failure, when it ran and failed.
    pub fn failure(&self) -> Option<&CheckFailure> {
        match self {
            Checked::Failed(failure) => Some(failure),
            Checked::Passed | Checked::NotChecked(_) => None,
        }
    }

    /// [`Checked::failure`], taken.
    pub fn into_failure(self) -> Option<CheckFailure> {
        match self {
            Checked::Failed(failure) => Some(failure),
            Checked::Passed | Checked::NotChecked(_) => None,
        }
    }

    /// Whether the check ran and passed. A check that did not run did not pass.
    pub fn passed(&self) -> bool {
        matches!(self, Checked::Passed)
    }

    /// The check as a step that keeps a result only once it passes reads it: `None` when it
    /// passed, the failure when it failed, and the error why when it did not run on a B-rep
    /// (SMLib refuses the body), so the step does not take an unchecked result as verified. A
    /// mesh body reads as it always has, `None`: SMLib's check does not apply to it.
    ///
    /// # Errors
    /// SMLib refuses the body, so its check did not run.
    pub fn gate(self) -> Result<Option<CheckFailure>, KernelError> {
        match self {
            Checked::Passed | Checked::NotChecked(NotChecked::Mesh) => Ok(None),
            Checked::Failed(failure) => Ok(Some(failure)),
            Checked::NotChecked(why @ NotChecked::Refused(_)) => Err(KernelError::Failed(format!("SMLib's check did not run: {why}"))),
        }
    }
}
