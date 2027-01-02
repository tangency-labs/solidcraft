//! The B-rep kernel, solidcore (tangency-labs/solidcore, the Rust port of NVIDIA's SMLib,
//! Apache-2.0), behind a safe wrapper. Only `crates/kernel` uses this crate (ADR 0002).
//!
//! Every call runs in a solidcore kernel of its own, never changes its inputs, turns solidcore's
//! errors into [`Error`] and catches its panics ([`Error::Internal`]).
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use std::path::Path;

mod check;
mod core;
pub mod export;
pub mod failure;
pub mod flat;
pub mod history;
pub mod import;
mod measure;
mod ops;
pub mod pcurves;
mod sheets;
mod split;
pub mod ssi;
pub mod stop;
pub mod sweeps;
pub mod trace;
pub mod trim;

pub use check::CheckLevel;
pub use check::CheckReport;
pub use measure::MEASURE_ACCURACY;
pub use measure::MassProperties;
pub use measure::PointClass;
pub use measure::PointQueries;
pub use ops::Blend;
pub use ops::BooleanOp;
pub use ops::ChamferCorner;
pub use ops::ChamferCornerScope;
pub use ops::ChamferSecond;
pub use ops::EdgeTurn;
pub use ops::Hole;
pub use ops::HoleEdge;
pub use ops::MAX_POINTS;
pub use ops::MAX_UNION_BREPS;
pub use ops::Overflow;
pub use ops::OverflowScope;
pub use ops::PairedRiserScope;
pub use ops::PickedFace;
pub use ops::Turn;
pub use ops::chamfer_corner;
pub use ops::chamfer_corner_scope;
pub use ops::overflow;
pub use ops::overflow_scope;
pub use ops::paired_riser;
pub use ops::paired_riser_scope;

/// Why an SMLib call failed.
#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    /// SMLib's own status (1001 `SM_ERR`, 1007 `SM_ERR_INVALID_INPUT`, …).
    Status(i32),
    /// An argument the C API rejected before SMLib saw it.
    Argument,
    /// SMLib reported success but returned no body (for a boolean: the result is empty).
    Empty,
    /// SMLib reported success, but a solid input gave a result that is not a closed solid.
    NotSolid,
    /// SMLib reported success, but a check refuses the result for something else than being open:
    /// solidcore-ops' `NotSolidBecause`, kept whole ([`Error::no_solid`] tells the two apart). A
    /// caller that tries again after [`Error::NotSolid`] does after this one too
    /// ([`Error::is_no_solid`]).
    ResultRefused(solidcore_ops::Error),
    /// Selection point `point` is farther than the tolerance from every candidate vertex, edge or face.
    NoMatch { point: usize },
    /// Selection point `point` is equally near to two candidate vertices, edges or faces.
    Ambiguous { point: usize },
    /// No room for the operation: faces moved in or a closed sheet thickened inward leave none
    /// inside the body, or a blend is larger than the faces it rolls on allow. A shell's wall
    /// that leaves none is [`Error::WallLeavesNoRoom`].
    NoRoom,
    /// A shell's inward wall that leaves no cavity, with its sizes (solidcore-ops'
    /// `WallLeavesNoRoom`, solidcraft#27213): the wall; how far in from the faces it is offset
    /// from a point had to be shown to be (more than this: the wall and half the kernel's
    /// resolution); the deepest point the kernel's room test reached (not a proof; `None` where
    /// it reached none); and whether a point that deep was found but its distance not proved.
    WallLeavesNoRoom { wall: f64, needs: f64, deepest: Option<f64>, unproved: bool },
    /// An offset whose walls would meet (a shell's): the offsets of two faces touch without
    /// crossing, a hole's wall offset just reaching a side's, so the result would pinch to
    /// nothing along a line. A thinner or a thicker wall builds.
    WallsTouch,
    /// A shell or offset that failed on a body with a face whose outline touches itself at
    /// `at`: a corner of one of its loops on another loop, within the two's tolerances (a pad
    /// or hole whose corner reaches the face's edge there). The walls offset from the two
    /// would meet at that point, which the offset does not build. Moved clear of the edge,
    /// or across it, the feature shells. `detail` is the kernel's own failure, kept whole.
    OutlineTouches { at: [f64; 3], detail: String },
    /// A blend larger than its faces allow, refused with a smaller size (solidcore-ops'
    /// `Error::TooLarge`): the size, what it sizes, a point at the middle of the edge it was found
    /// for, a point on the limiting face, and why there is no room, when the refusal names them.
    /// `builds`: solidcore built the blend at `size` (a blend of one size: solidcore builds its
    /// estimate once, at the blend's own rigor); else `size` is solidcore's estimate of the
    /// largest that fits, not shown to build, or 0 where that estimate was built and refused
    /// (no size named). `below` preserves an open geometric bound independently of
    /// whether a complete blend has been built at a smaller size.
    TooLarge { size: f64, kind: FitKind, at: Option<[f64; 3]>, face: Option<[f64; 3]>, why: Option<RoomReason>, builds: bool, below: Option<f64> },
    /// A corner's setback too short for its fill: solidcore's `BlendRefusal::SetbackTooShort`
    /// from the fill's test, the corner's fill not certified at the setback asked. `least` is
    /// the least setback solidcore's fill takes, `at` the corner's point when solidcore gives
    /// it. `builds`: solidcore's fill is the corner, so a setback of `least` builds it; where
    /// another patch replaces it (a G2 corner), `least` is only what solidcore's corner needs,
    /// not a setback shown to build.
    /// `rails_cross`: where the rounds' contact lines (rails) cross the corner's edges, the
    /// farthest from it, when solidcore refused the setback as short of that (`RailsCross`); a
    /// setback must reach past it.
    SetbackTooShort { least: f64, at: Option<[f64; 3]>, builds: bool, rails_cross: Option<f64> },
    /// A shell, offset or thicken whose wall is thicker than a face curves: the face's offset
    /// folds (solidcore's `OffsetFailure::Folds`). The largest wall that works,
    /// when solidcore names one, and a point of the face where the fold is proved, when it
    /// gives one.
    WallFolds { largest: Option<f64>, at: Option<[f64; 3]> },
    /// SMLib cannot build this operation exactly.
    Unsupported,
    /// A draft refused by the kernel whose drafted face would cut through a face it does not
    /// meet (solidcore's `drafted_through`): a hole's wall within the draft of the side. `at` is a
    /// point of that face between the face's plane and its drafted plane, `depth` how far it
    /// lies past the drafted plane.
    DraftCutsThrough { at: [f64; 3], depth: f64 },
    /// A face move whose tangent blends cannot follow the moved faces, with solidcore's reason
    /// (`SmOffsetFacesExecutive`'s refusal comment): `exact` false where the blend cannot be taken
    /// off and put back ([`Error::Unsupported`] without a reason), true where following it needs a
    /// surface or edge continued that cannot be continued exactly ([`Error::NotExact`] without
    /// one).
    BlendsNotFollowed { exact: bool, why: String },
    /// A blend's edges meet at a vertex of a kind no SMLib blend corner handles yet: solidcore's
    /// reason and the vertex's point, where it notes them.
    CornerUnsupported { why: Option<String>, at: Option<[f64; 3]> },
    /// A blend whose edge touches another edge of a face beside it tangentially at `at`, where
    /// that face narrows to a point, so no blend of any size fits there (#16404).
    FaceClosesToPoint { at: Option<[f64; 3]>, walls_gap: Option<f64> },
    /// A swept turn ([`Turn::Swept`]) solidcore does not build at the corner `at`: `room` where
    /// no radius builds it (a sharp concave side edge between the rounds, solidcore's `NoRoom`),
    /// else not supported there (`CornerUnsupported`: unequal or variable rounds, a corner of
    /// four edges, a curved, drafted or tangent side edge); `why` is solidcore's reason.
    TurnRefused { room: bool, why: String, at: Option<[f64; 3]> },
    /// SMLib does not set back the corner of corner point `corner`: SMLib sets back a corner
    /// only where every edge meeting it is blended and they are all convex or all concave.
    CornerRefused { corner: usize },
    /// SMLib reported success but the operation did nothing: a blend that made no face, a face
    /// move or draft that moved no face.
    NoEffect,
    /// A split tool runs into a face and ends inside it, leaving a crack, and no tool cuts any
    /// face through: the tool, taken over its whole surface, does not reach across.
    ToolStopsShort,
    /// The answer is not exact in the input's geometry (a box that would wrap round its
    /// surface, an analytic surface whose speed across a side varies along it).
    NotExact,
    /// An extension too far for its surface (solidcore-ops' `TooFar`): why, as the kernel says
    /// it (a pole, an apex or a full turn reached, a weight vanishing, the length not measurable
    /// to the kernel's stop; a trimmed face's offset folding or leaving its surface, its grown
    /// trim running past the surface's continuation or across its outline), and the longest
    /// distance that works, when the kernel names one. A shorter extension may build.
    ExtendTooFar { largest: Option<f64>, why: solidcore_ops::extend::ExtendRefusal },
    /// A drafted extrusion could not close the corner (or wall) at `at` on its profile, for `why`;
    /// for a wall that closes before the far end, where it does, when that is known.
    Corner { why: sweeps::CornerRefusal, at: [f64; 3], closing: Option<sweeps::WallClosing> },
    /// solidcore found its own state inconsistent part way through a call (a hole it rebuilt did
    /// not close).
    Exception,
    /// A B-rep record SMLib cannot take (see [`import::Unsupported`]).
    Record(import::Unsupported),
    /// solidcore reported an error (the call, then its message).
    Solidcore(String),
    /// A union left one of its solids open to the outside
    /// ([`solidcore_ops::Error::SolidLeaks`]): the call, then solidcore's message, and whether
    /// a union of copies places a face elsewhere, so that it can still help.
    SolidLeaks { by_rule: bool, words: String },
    /// A refusal solidcore-ops types, carried as it is: the app words it from its fields
    /// (an offset refused with its reason, [`solidcore_ops::Error::OffsetRefused`]; a fillet or
    /// chamfer failed with the kernel's statement of why, [`solidcore_ops::Error::BlendFailed`]).
    Refused(solidcore_ops::Error),
    /// SMLib rejected its input and solidcore said why (`SM_ERR_INVALID_INPUT` with its reason:
    /// `SolidError::InvalidInput`, or solidcore-ops' `Refused`): the routine that rejected it and
    /// what was wrong, rather than the bare status.
    Rejected { operation: &'static str, reason: &'static str },
    /// A typed refusal together with the kernel's complete diagnostic, including its
    /// operation, entities and nested causes. The refusal remains available as data.
    RefusedWithDiagnostic { refusal: solidcore_ops::Error, diagnostic: String },
    /// solidcore panicked; the guard caught it (the call, then the panic's message).
    Internal(String),
    /// A classification that needs one nearest point on a face's surface found `found` of them
    /// (the kernel's `compute_point_parameters`, its `IntersectFailure::NotOneFoot`): the
    /// point's place on the face is undecided, the operation refuses. Status `SM_ERR`.
    NotOneFoot {
        /// How many nearest points the wider solve found.
        found: usize,
    },
    /// A step of SMLib solidcore has not ported yet, refused rather than built another way: what
    /// is missing, and the solidcore issue that ports it; or what solidcore cannot build yet, in
    /// its words (solidcore-ops' `Unsupported`, a blend corner of a kind it has no patch for).
    Unported(&'static str),
    /// The work's token was stopped ([`stop::Stop::stop`]) before or during the call: no result,
    /// even one solidcore finished first. Never a failure of the operation on its input.
    Cancelled(&'static str),
}

/// Why a blend has no room, and what the largest size that builds a refused blend sizes
/// ([`Error::TooLarge`]): ops' own, as its refusal gives them.
pub use solidcore_ops::FitKind;
pub use solidcore_ops::RoomReason;
pub use solidcore_ops::offset::{ShellNotes, ShellRules, ThickWall};

impl Error {
    /// The error for a result `e` says is no solid, `None` for any other error: open (or solids
    /// touching where they may not) is [`Error::NotSolid`], refused by a later check
    /// [`Error::ResultRefused`].
    pub(crate) fn no_solid(e: &solidcore_ops::Error) -> Option<Error> {
        use solidcore_ops::SolidTest;
        Some(match e.not_solid_test()? {
            SolidTest::NotManifold | SolidTest::NotClosedSolids => Error::NotSolid,
            _ => Error::ResultRefused(e.clone()),
        })
    }

    /// Whether the call gave a result that is no solid: open, or refused by a check.
    pub fn is_no_solid(&self) -> bool {
        matches!(self, Error::NotSolid | Error::ResultRefused(_))
    }

    /// Whether this error is a failed radial-sector search during `make_faceuse`, for which a
    /// union can be retried in reverse order or on rebuilt native operands.
    pub(crate) fn is_radial_sector_failure(&self) -> bool {
        matches!(self, Error::Solidcore(msg) if msg.contains("boolean::merge::p2::make_faceuse") && msg.contains("no radial edge use"))
    }

    /// Whether a union left one of its solids open to the outside, for which it is tried again.
    pub(crate) fn is_solid_leak(&self) -> bool {
        matches!(self, Error::SolidLeaks { .. })
    }

    /// Whether `holds` is true of the solidcore-ops error this one stands for: the refusal it
    /// carries, or a status passed on, as solidcore-ops' own. What a status means is
    /// solidcore-ops' to say; nothing here reads the number (RFC 0024 §7.3).
    #[allow(deprecated)] // solidcore-ops' bare status: goes with this crate's own (#25055)
    fn stands_for(&self, holds: impl Fn(&solidcore_ops::Error) -> bool) -> bool {
        use solidcore_ops::Error as Ops;
        match self {
            Error::Status(status) => holds(&Ops::Status(*status)),
            Error::Refused(refusal) | Error::RefusedWithDiagnostic { refusal, .. } => holds(refusal),
            _ => false,
        }
    }

    /// Whether the work was stopped (cancelled, or out of the fuel its caller gave it) rather than
    /// answered: it says nothing of the input. A call made inside another
    /// ([`solidcore_ops::Error::Reentered`]) is a failure, no stop.
    pub fn is_stopped(&self) -> bool {
        use solidcore_ops::Error as Ops;
        matches!(self, Error::Cancelled(_)) || self.stands_for(|e| matches!(e, Ops::Cancelled | Ops::OutOfFuel { .. }))
    }

    /// A kernel failure with no type yet ([`solidcore_ops::Error::is_generic_kernel_failure`]).
    pub fn is_generic_kernel_failure(&self) -> bool {
        self.stands_for(solidcore_ops::Error::is_generic_kernel_failure)
    }

    /// A profile that reaches across the axis it is turned about
    /// ([`solidcore_ops::Error::is_axis_inside_face`]).
    pub fn is_axis_inside_face(&self) -> bool {
        self.stands_for(solidcore_ops::Error::is_axis_inside_face)
    }

    /// An operation the kernel failed naming no size or input to change
    /// ([`solidcore_ops::Error::is_failed_operation`]).
    pub fn is_failed_operation(&self) -> bool {
        self.stands_for(solidcore_ops::Error::is_failed_operation)
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Status(_) if self.stands_for(solidcore_ops::Error::is_input_rejected_without_reason) => {
                write!(f, "SMLib rejected the input (SM_ERR_INVALID_INPUT)")
            }
            Error::Status(s) => write!(f, "SMLib failed (status {s})"),
            Error::Argument => write!(f, "invalid argument for SMLib"),
            Error::Empty => write!(f, "SMLib returned an empty body"),
            Error::NotSolid => write!(f, "SMLib's result is not a closed solid"),
            Error::ResultRefused(e) => refused_result_words(f, e),
            Error::NotOneFoot { found } => write!(f, "a classification found {found} nearest points on the face's surface, where one is needed"),
            Error::NoMatch { point } => write!(f, "selection point {} is not near any vertex, edge or face", point + 1),
            Error::Ambiguous { point } => write!(f, "selection point {} is equally near to two vertices, edges or faces", point + 1),
            Error::NoRoom => write!(f, "there is no room for it: an offset leaves none inside the body, or a blend is larger than its faces allow"),
            // solidcore-ops' own words, once
            &Error::WallLeavesNoRoom { wall, needs, deepest, unproved } => {
                write!(f, "{}", solidcore_ops::Error::WallLeavesNoRoom { wall, needs, deepest, unproved })
            }
            Error::WallsTouch => write!(f, "the offset's walls would meet along a line, which leaves no solid there"),
            Error::OutlineTouches { at: [x, y, z], detail } => write!(
                f,
                "a face's outline touches itself at ({x:.5}, {y:.5}, {z:.5}), where a corner of one of its loops lies on another, and the offset does not build walls that meet at a point; the kernel's failure: {detail}"
            ),
            Error::TooLarge { size, kind, at, face, why, builds, below } => {
                write!(f, "the blend is larger than its faces allow")?;
                if let Some([x, y, z]) = at {
                    write!(f, " at the edge at ({x:.3}, {y:.3}, {z:.3})")?;
                }
                if let Some([x, y, z]) = face {
                    write!(f, ", limited by the face containing ({x:.3}, {y:.3}, {z:.3})")?;
                }
                if let Some(why) = why {
                    write!(f, ": {}", why.words_for(*kind))?;
                }
                if *builds {
                    write!(f, "; it builds at a {} of {size}", kind.word())
                } else if *size > 0.0 {
                    write!(f, "; the largest {} that fits is {size}", kind.word())
                } else if let Some(limit) = below.filter(|v| v.is_finite() && *v > 0.0) {
                    write!(f, "; the geometry limits the {} to {limit}; a smaller size may still fail at corners", kind.word())
                } else {
                    Ok(())
                }
            }
            Error::SetbackTooShort { least, at, builds, rails_cross } => {
                match rails_cross {
                    Some(cross) => write!(f, "the setback stops short of where the rounds' contact lines meet, {cross} from the corner")?,
                    None => write!(f, "the setback is too short for the corner's fill")?,
                }
                if let Some([x, y, z]) = at {
                    write!(f, " at ({x:.3}, {y:.3}, {z:.3})")?;
                }
                if *builds {
                    write!(f, "; the smallest setback that builds is {least}")
                } else if rails_cross.is_some() {
                    write!(f, "; a setback must be more than that")
                } else {
                    write!(f, ": solidcore's corner needs a setback of at least {least}")
                }
            }
            Error::WallFolds { largest, .. } => {
                write!(f, "the wall is thicker than a face curves, so the face's offset folds")?;
                match largest {
                    Some(w) => write!(f, "; the largest wall that works is {w}"),
                    None => Ok(()),
                }
            }
            Error::Unsupported => write!(f, "not supported yet: SMLib cannot build this exactly"),
            Error::DraftCutsThrough { at: [x, y, z], depth } => write!(
                f,
                "a drafted face would cut through the face at ({x:.3}, {y:.3}, {z:.3}), which reaches {depth:.3} past it and meets no edge of it"
            ),
            Error::CornerUnsupported { why, at } => {
                write!(f, "not supported yet: a corner of this kind is not supported yet by SMLib's blends")?;
                if let Some([x, y, z]) = at {
                    write!(f, " at ({x:.3}, {y:.3}, {z:.3})")?;
                }
                if let Some(why) = why {
                    write!(f, ": {why}")?;
                }
                Ok(())
            }
            Error::FaceClosesToPoint { at, walls_gap } => {
                if let Some(gap) = walls_gap {
                    write!(f, "the walls on either side of a face beside the blend's edge touch only along a line")?;
                    if let Some([x, y, z]) = at {
                        write!(f, " through ({x:.3}, {y:.3}, {z:.3})")?;
                    }
                    return write!(
                        f,
                        ", so that face narrows to a point there (it is at most {gap:.3} mm wide beside the edge) and no blend of any size fits there; \
                         make the walls overlap there, or move them apart by more than twice the blend's size"
                    );
                }
                write!(f, "a face beside the blend's edge narrows to a point")?;
                if let Some([x, y, z]) = at {
                    write!(f, " at ({x:.3}, {y:.3}, {z:.3})")?;
                }
                write!(f, ", where the edge touches another edge of that face tangentially, so no blend of any size fits there")
            }
            Error::TurnRefused { why, at, .. } => {
                write!(f, "the swept corner is not built")?;
                if let Some([x, y, z]) = at {
                    write!(f, " at ({x:.3}, {y:.3}, {z:.3})")?;
                }
                write!(f, ": {why}")
            }
            Error::CornerRefused { corner } => write!(
                f,
                "not supported yet: SMLib does not set back corner {}: it sets back a corner only where every edge meeting it is blended, all convex or all concave",
                corner + 1
            ),
            Error::NoEffect => write!(f, "SMLib made no change: it reported success, but the operation did nothing"),
            Error::ToolStopsShort => write!(f, "the tool runs into the face but ends inside it, so it cuts nothing off"),
            Error::NotExact => write!(f, "SMLib cannot build this exactly in the input's geometry"),
            Error::ExtendTooFar { largest, why } => {
                write!(f, "the extension is too far for its surface ({why:?})")?;
                match largest {
                    Some(l) => write!(f, "; the longest that works is {l}"),
                    None => Ok(()),
                }
            }
            Error::Corner { why, at, closing } => {
                let at = format!("({:.4}, {:.4}, {:.4})", at[0], at[1], at[2]);
                match why {
                    sweeps::CornerRefusal::Apart => write!(f, "the draft's continued curves do not meet at the corner at {at}"),
                    sweeps::CornerRefusal::WallCloses => write!(f, "the draft closes a wall at {at}, before or at the far end"),
                    sweeps::CornerRefusal::NotExact => {
                        write!(f, "the draft cannot continue the walls exactly: the curve from {at} is neither a line nor an arc")
                    }
                }?;
                closing.iter().try_for_each(|c| write!(f, "{c}"))
            }
            Error::BlendsNotFollowed { exact: true, why } => write!(f, "SMLib cannot build this exactly in the input's geometry: {why}"),
            Error::BlendsNotFollowed { exact: false, why } => write!(f, "SMLib cannot do this yet: {why}"),
            Error::Exception => write!(f, "SMLib raised an internal exception"),
            Error::Record(u) => write!(f, "{u}"),
            Error::Solidcore(e) | Error::SolidLeaks { words: e, .. } => write!(f, "solidcore: {e}"),
            Error::Refused(e) => write!(f, "{e}"),
            Error::Rejected { operation, reason } => write!(f, "SMLib rejected the input: {reason} ({operation})"),
            // (#26460) a refusal with no kernel detail is said alone, with no separator after it
            Error::RefusedWithDiagnostic { refusal, diagnostic } if diagnostic.is_empty() => write!(f, "{refusal}"),
            Error::RefusedWithDiagnostic { refusal, diagnostic } => write!(f, "{refusal}: {diagnostic}"),
            Error::Internal(e) => write!(f, "solidcore failed internally in {e}"),
            Error::Unported(what) => write!(f, "not supported yet: {what}"),
            Error::Cancelled(call) => write!(f, "{call}: cancelled"),
        }
    }
}

/// The words of [`Error::ResultRefused`]: what the check found and where, and what to try. Never
/// "at the edge at (x, y, z)", which a blend's own refusals say of an edge that was picked: the
/// app looks that edge up among the picks.
fn refused_result_words(f: &mut std::fmt::Formatter<'_>, e: &solidcore_ops::Error) -> std::fmt::Result {
    use solidcore_ops::SolidTest;
    match e.not_solid_test() {
        Some(SolidTest::VolumeNegative) => return write!(f, "the result came out inside out. Try a slightly different size or position"),
        Some(SolidTest::VolumeUndecided) => {
            return write!(f, "SMLib could not tell the inside of the result from its outside. Try a slightly different size or position");
        }
        _ => {}
    }
    write!(f, "the result has a faulty face or edge")?;
    match e.not_solid_at() {
        Some([x, y, z]) => write!(f, " near ({x:.3}, {y:.3}, {z:.3}). Look at the faces that meet there, or try a slightly different size"),
        None => write!(f, ", so it was not kept. Try a slightly different size or position"),
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

/// Names this crate's fix set ([`trace::fixes`]) to solidcore-ops' session, so the calls the
/// app makes through solidcore-ops run with the fixes its modelling runs with. An application
/// calls it once as it starts; it is also done before this crate's first kernel call. Calling
/// it again does nothing.
pub fn start() {
    core::start();
}

/// Where failing calls leave their inputs for replay ([`core::dump`]); `None` turns that off.
pub fn set_dump_dir(dir: Option<&Path>) {
    core::dump::set_dir(dir.map(Path::to_path_buf));
}

/// The kernel call running right now, if any: for crash reports. Takes no lock.
pub fn current_call() -> Option<String> {
    core::dump::current()
}

/// Keeps one of the kernels calls run on out of use until dropped: the next calls run on another.
/// For tests of what happens when a design's bodies come from a kernel that is busy elsewhere.
#[doc(hidden)]
pub fn hold_a_kernel() -> core::HeldKernel {
    core::hold_a_kernel()
}

/// Is this thread inside a solidcore call? A panic there is caught and becomes
/// [`Error::Internal`]; crash reports mark it recovered.
pub fn in_call() -> bool {
    core::in_call()
}

/// Every pooled kernel's profile (solidcore's `profile` feature), written as JSON Lines: the
/// scopes and counted work of its calls so far (feature `solidcore-profile`).
///
/// # Errors
///
/// Those of writing to `w`.
#[cfg(feature = "solidcore-profile")]
pub fn write_kernel_profiles(w: &mut impl std::io::Write) -> std::io::Result<()> {
    core::write_kernel_profiles(w)
}

/// [`solidcore_ops::session::profiled`], re-exported so the applications can dump each
/// solidcore-ops call's kernel profile (feature `solidcore-profile`).
#[cfg(feature = "solidcore-profile")]
pub use solidcore_ops::session::profiled;

/// A panic inside a solidcore call, which the call catches as it catches any
/// ([`Error::Internal`], the kernel replaced by a fresh one): the crash-report check
/// (`diagnostics.crash_test`'s kernel mode). The crate's one deliberate panic.
#[allow(clippy::panic)]
pub fn crash_test() -> Result<()> {
    core::run("crash test", |_| -> std::result::Result<(), solidcore::SolidError> {
        std::panic::panic_any(String::from("crash test: an internal error in the kernel"))
    })
}

/// A B-rep. Immutable: operations return new bodies.
pub struct Brep {
    body: core::Body,
    /// Every bounded region with more than one shell had its outer shell confirmed on import.
    enclosing_shell_order_proven: bool,
    /// A face was read on its written cylinder over a found one ([`Brep::reads_written_cylinders`]).
    written_cylinders: bool,
    /// solidcore's body as the record it was made from gave it ([`Brep::copy_as_made`]); `None` for
    /// a body made another way, a copy among them. Boxed, as few bodies have one.
    as_made: Option<Box<solidcore_ops::body::BodyStamp>>,
    /// The body's number in a trace ([`trace`]).
    id: u64,
}

impl std::fmt::Debug for Brep {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("smlib::Brep")
    }
}

impl Brep {
    /// A body solidcore made.
    fn made_core(body: core::Body) -> Brep {
        Brep { body, enclosing_shell_order_proven: false, written_cylinders: false, as_made: None, id: trace::next_id() }
    }

    /// solidcore's body.
    fn core(&self) -> &core::Body {
        &self.body
    }

    /// An axis-aligned box from its lower corner, with positive edge lengths (mm).
    pub fn make_box(origin: [f64; 3], size: [f64; 3]) -> Result<Brep> {
        let r = core::make_box(origin, size).map(Brep::made_core);
        trace::made("make_box", &[], &r, || serde_json::json!({"origin": origin, "size": size}));
        r
    }

    /// Reads a native SMLib `.smb` file.
    pub fn read(path: &Path, ascii: bool) -> Result<Brep> {
        core::file::read(path, ascii).map(Brep::made_core)
    }

    /// Writes this body to a native SMLib `.smb` file.
    pub fn write(&self, path: &Path, ascii: bool) -> Result<()> {
        core::file::write(self.core(), path, ascii)
    }

    /// A deep copy.
    pub fn try_clone(&self) -> Result<Brep> {
        let r = core::transform::copy(self.core()).map(Brep::made_core);
        trace::made("copy", &[self], &r, || serde_json::json!({}));
        r
    }

    /// This body, just made from a record, noted as it is now for [`Brep::copy_as_made`]. Called
    /// last: a write after it would make the body look written to.
    fn noted_as_made(mut self) -> Brep {
        self.as_made = Some(Box::new(self.core().stamp()));
        self
    }

    /// [`Brep::try_clone`] of a body made from a record ([`Brep::from_record`]), as the record
    /// gave it: `None` when something was written to it since (a measure makes the UV trims a face
    /// lacks, and raises tolerances with them), or when it was made another way.
    pub fn copy_as_made(&self) -> Result<Option<Brep>> {
        let unwritten = || self.as_made.as_ref().is_some_and(|made| **made == self.core().stamp());
        if !unwritten() {
            return Ok(None);
        }
        let copy = self.try_clone()?;
        // Asked again: another thread may have written to the body before the copy was made.
        Ok(unwritten().then_some(copy))
    }

    /// Runs `f` with this body, as it is now, told checked: SMLib's whole check of it passed
    /// (the caller's own check of the same body). The first blend `f` makes of it, unchanged,
    /// takes it as checked rather than checking it again; any other blend checks its input.
    /// Tell only a pass.
    pub fn with_input_checked<R>(&self, f: impl FnOnce() -> R) -> R {
        core::blend::input_checked_within(self.core(), f)
    }

    /// This body moved by the affine `matrix` (column-major: columns 0–2 the images of x, y and
    /// z, column 3 the translation), as SMLib's `SmBrep::Transform` takes a matrix: reflections
    /// mirror it, a non-uniform scale or a shear turns its geometry into NURBS, tolerances scale
    /// with it.
    pub fn transformed(&self, matrix: &[[f64; 4]; 4]) -> Result<Brep> {
        let r = core::transform::transform(self.core(), matrix).map(Brep::made_core);
        trace::made("transform", &[self], &r, || serde_json::json!({"matrix": matrix}));
        r
    }

    /// A copy of this body turned about its centre by `turn`, where it is one whole ball: the same
    /// body in the same place, its poles and its seam elsewhere (#32271). `None` for any other body.
    pub fn turned_ball(&self, turn: solidcore_ops::session::BallTurn) -> Result<Option<Brep>> {
        let r = core::transform::turned_ball(self.core(), turn).map(|b| b.map(Brep::made_core));
        trace::maybe("turned_ball", &[self], &r, || serde_json::json!({"turn": format!("{turn:?}")}));
        r
    }

    /// The enclosed volume (mm³) at `relative_accuracy` (SMLib clamps it to [1e-8, 1e-1]).
    pub fn volume(&self, relative_accuracy: f64) -> Result<f64> {
        core::volume(self.core(), relative_accuracy)
    }

    /// Face, edge and vertex counts.
    pub fn counts(&self) -> Result<[usize; 3]> {
        core::counts(self.core())
    }
}

#[cfg(test)]
mod tests;
