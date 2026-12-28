//! Typed refusals of solidcore's adapter that the application reads by their variants, with their
//! words: a lip's band ([`LipRefusal`]), an emboss along a face's normal ([`EmbossRefusal`]), a repair with nothing to do ([`RepairRefusal`], with the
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

/// Why an emboss raised along a face's normal, stopped at a face's edge or put on several faces
/// is refused, in words that say what to change.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum EmbossRefusal {
    /// No target face was given.
    #[error("needs at least one target face")]
    NoTargetFace,
    /// More target faces than one emboss takes.
    #[error("at most 64 target faces")]
    TooManyFaces,
    /// The depth or the number of profiles is out of range.
    #[error("needs finite nonzero depth and 1..4096 profiles")]
    DepthOrProfiles,
    /// The sketch's frame or the pick cannot be used: axes not square, or not finite.
    #[error("invalid sketch frame or selected point")]
    BadSketchFrame,
    /// The target face is not one of the body's.
    #[error("selected face")]
    NoSuchFace,
    /// Normal to face: the line along the sketch's normal through the middle of the profiles
    /// misses the target face's surface.
    #[error("the middle of the profiles is not over the target face along the sketch's normal: move the profiles over the face")]
    MiddleOffFace,
    /// Normal to face on a cylinder wall: the sketch faces the other side of the wall.
    #[error("the sketch faces away from this side of the wall: pick the side of the wall the sketch faces, or flip the sketch")]
    FacesAwayFromWall,
    /// Normal to face on a sphere: the sketch faces the other side of it.
    #[error("the sketch faces away from this side of the sphere: pick the side the sketch faces, or flip the sketch")]
    FacesAwayFromSphere,
    /// Normal to face on a cone, torus or freeform face: the sketch faces its other side.
    #[error("the sketch faces away from this side of the face: pick the side the sketch faces, or flip the sketch")]
    FacesAwayFromFace,
    /// A sketch touching an outside wall from inside, which the wrap cannot take.
    #[error("sketch normal must point outwards from the exterior wall")]
    SketchFacesIntoWall,
    /// Stop at face edge on a cylinder wall: the sketch's normal runs along the wall's axis.
    #[error("the sketch's normal runs along the wall's axis, so the profiles never reach the wall")]
    NormalAlongAxis,
    /// Normal to face on a plane: the profiles run off it onto more than one round tangent to it.
    #[error(
        "the profiles run off the target face onto {count} rounds beside it, and an emboss carries on onto one: move them so they run onto one round, or pick it"
    )]
    OntoSeveralWalls {
        /// How many rounds the profiles run onto.
        count: usize,
    },
    /// Normal to face on a sphere: a deboss as deep as the radius.
    #[error("the depth reaches the sphere's centre: make it smaller")]
    DepthReachesCentre,
    /// Normal to face on a sphere: the profiles reach so far from their middle that a length
    /// would shrink by more than a tenth (`SIZE_TOLERANCE` in feature-plastic).
    #[error(
        "on this sphere a profile keeps its size within 10% only within {most:.2} mm of the middle of the profiles, and they reach {reach:.2} mm: make them smaller, or use Normal to sketch"
    )]
    ShrinksOnSphere {
        /// How far from the middle a profile may reach.
        most: f64,
        /// How far the profiles reach.
        reach: f64,
    },
    /// Normal to face on a cone, torus or freeform face: the face's normal turns so far under the
    /// profiles that a length would change by more than a tenth (`SIZE_TOLERANCE` in feature-plastic).
    #[error("this face curves too much under the profiles for them to keep their size within 10%: make them smaller, or use Normal to sketch")]
    CurvesTooMuch,
    /// Normal to face on a cone, torus or freeform face: the profiles have more lines and curves
    /// than are checked against the face.
    #[error("the profiles have {count} lines and curves, and at most {most} go onto a curved face: emboss them in parts, or use Normal to sketch")]
    TooDetailed {
        /// How many lines and curves the profiles have.
        count: usize,
        /// How many are taken.
        most: usize,
    },
    /// Normal to face: the face has no normal at a point under the profiles.
    #[error("the target face has no normal under the profiles")]
    NoNormal,
    /// Normal to face without the stop: profiles (numbered from 1, of `of`; none named when the
    /// face does not say which) run off the target face.
    #[error("{} the target face: move {} onto the face, or turn on Stop at face edge to trim {}", runs_off(profiles, *of), them(profiles), them(profiles))]
    RunsOffFace {
        /// The profiles that run off, numbered from 1; empty when not known one by one.
        profiles: Vec<usize>,
        /// How many profiles there are.
        of: usize,
    },
    /// Stop at face edge: nothing of the profiles lies over the target face.
    #[error("no part of the profiles lies on the target face")]
    NothingOnFace,
    /// The face cannot be offset to the depth, so the emboss has no slab to keep.
    #[error("this face could not be offset to the emboss's depth ({0}): try a smaller depth, or Normal to sketch")]
    NotOffset(String),
    /// Several target faces: a profile lies over none of them along the sketch's normal.
    #[error("a profile lies over none of the target faces along the sketch's normal: move it over one")]
    OverNoTargetFace,
    /// The profiles would cut the whole body away.
    #[error("the profiles would leave nothing of the body")]
    NothingLeft,
}

fn runs_off(profiles: &[usize], of: usize) -> String {
    let names: Vec<String> = profiles.iter().map(ToString::to_string).collect();
    match names.split_last() {
        None => "a profile runs off".to_owned(),
        Some((last, [])) => format!("profile {last} of {of} runs off"),
        Some((last, rest)) => format!("profiles {} and {last} of {of} run off", rest.join(", ")),
    }
}

fn them(profiles: &[usize]) -> &'static str {
    if profiles.len() > 1 { "them" } else { "it" }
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
    /// Patches would only double a loose flat sheet: its faces as the part given to the repair
    /// numbers them (zero-based), those of them it can tell.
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

    #[test]
    fn refusals_name_the_profiles_that_run_off() {
        let one = EmbossRefusal::RunsOffFace { profiles: vec![1], of: 2 };
        assert_eq!(one.to_string(), "profile 1 of 2 runs off the target face: move it onto the face, or turn on Stop at face edge to trim it");
        let two = EmbossRefusal::RunsOffFace { profiles: vec![1, 3], of: 3 };
        assert!(two.to_string().starts_with("profiles 1 and 3 of 3 run off the target face: move them"));
        let any = EmbossRefusal::RunsOffFace { profiles: vec![], of: 3 };
        assert!(any.to_string().starts_with("a profile runs off the target face: move it"));
    }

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
