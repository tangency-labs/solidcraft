//! Take off a constant-radius round on a body with no history ([`remove_blends`]: the round is
//! recognised from its faces and removed, its supports run on to their sharp edge), or change
//! its radius ([`resize_blend`]: removed and blended again at the new radius, as one edit on a
//! copy).
//!
//! - **Recognition** (the kernel's [`solidcore::blend::round_chain`]). A picked face is a round when it lies on a cylinder or a torus (or, at a
//!   corner of rounds, a sphere) and meets at least two faces that are not rounds of its radius
//!   tangentially: its supports. The pick grows along tangent edges into the faces of the same
//!   radius beside it, so a round picked in the middle of a tangent chain takes the chain
//!   ([`resize_blend`]).
//! - **One edit.** The removal and the new round run on one copy of the body; the body given
//!   is never changed. The sharp edge the removal leaves is never handed back, recorded or
//!   checked on its own: the new round is blended on it and the result checked once, by the
//!   blend's own finish.
//! - **Refusals.** Every refusal is a [`ResizeRefusal`]: the face is no round
//!   ([`ResizeRefusal::NotABlend`], with why), the removal is refused (with the kernel's
//!   cause, typed, never a bare status), or the new round is refused (the blend's own refusal,
//!   with the radius that fits where the kernel finds one).

use solidcore::sort::SliceSort as _;
use std::collections::{BTreeMap, BTreeSet};

use solidcore::blend::fillet_removal::delete_fillet_faces;
use solidcore::blend::round_chain::{round_chain, NotARound, RoundChain};
use solidcore::topology::{edge, Brep, EdgeId, FaceId};

use super::{blend, each_once, failure, Blend, Corners, MAX_SIZE};
use crate::body::Body;
use crate::{Error, Order};

/// What [`resize_blend`] made.
#[derive(Debug)]
pub struct Resized {
    /// The result, a new body; its faces are listed natively ([`Body::own_order`]).
    pub body: Body,
    /// The faces taken as the round, by index in the input's `order.faces`: the picks and the
    /// faces their tangent chain grew into.
    pub chain: Vec<usize>,
    /// The faces the round rolled on, by index in the input's `order.faces`.
    pub supports: Vec<usize>,
    /// The radius the round had.
    pub radius: f64,
    /// The faces the new round made, by index in the result's native face list.
    pub made: Vec<usize>,
}

/// Why a picked face is not a round [`remove_blends`] takes off.
#[derive(Clone, Debug, PartialEq)]
pub enum NotABlendWhy {
    /// Its surface is not a cylinder, torus or sphere: no constant radius.
    NotRound,
    /// The picks are rounds of different radii (the two named).
    RadiiDiffer {
        /// The first pick's radius.
        first: f64,
        /// The radius that differs.
        other: f64,
    },
    /// The round meets fewer than two faces tangentially besides its own chain: a hole, a
    /// boss's side or a shaft, not a round between two faces. `found` is how many it meets.
    NoSupports {
        /// The supports found.
        found: usize,
    },
    /// The kernel's removal does not take these faces as a round: its reason.
    NotRemovable {
        /// The kernel's statement of why.
        reason: String,
    },
}

/// A refusal of [`remove_blends`] or [`resize_blend`].
#[derive(Debug)]
#[non_exhaustive]
pub enum ResizeRefusal {
    /// No face, an index past `order.faces` or repeated, or a radius not finite, positive and
    /// at most [`MAX_SIZE`].
    Argument,
    /// A picked face (by index in `order.faces`) is not a round, and why.
    NotABlend {
        /// The face.
        face: usize,
        /// Why.
        why: NotABlendWhy,
    },
    /// The round was recognised but its removal was refused: the kernel's cause, typed.
    RemovalRefused {
        /// The round's faces, by index in `order.faces`.
        chain: Vec<usize>,
        /// The kernel's refusal.
        cause: Error,
    },
    /// The removal left no sharp edge between the supports to blend again.
    NoSharpEdge {
        /// The round's faces, by index in `order.faces`.
        chain: Vec<usize>,
    },
    /// The new round was refused: the blend's own refusal (too large, no room, ...).
    BlendRefused {
        /// The round's faces, by index in `order.faces`.
        chain: Vec<usize>,
        /// The blend's refusal.
        cause: Error,
    },
    /// The application cancelled the call ([`crate::cancel`]), whichever step it was in: no
    /// result, and the body given is unchanged.
    Cancelled,
    /// The call spent the fuel it was given ([`crate::fuel`]) before it finished: no result. Run
    /// again with more fuel to try harder.
    OutOfFuel {
        /// The work units it spent.
        spent: u64,
        /// The work units it was given.
        limit: u64,
    },
    /// The body could not be copied or read.
    Body(Error),
}

impl std::fmt::Display for ResizeRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Argument => write!(f, "no face, a face index out of range or repeated, or a radius out of range"),
            Self::NotABlend { face, why } => match why {
                NotABlendWhy::NotRound => write!(f, "face {face} is not a round: its surface has no constant radius"),
                NotABlendWhy::RadiiDiffer { first, other } => {
                    write!(f, "the picked rounds differ in radius ({first} and {other})")
                }
                NotABlendWhy::NoSupports { found } => write!(
                    f,
                    "face {face} is not a round between two faces: it meets {found} face(s) tangentially"
                ),
                NotABlendWhy::NotRemovable { reason } => {
                    write!(f, "face {face} is not a round the kernel removes: {reason}")
                }
            },
            Self::RemovalRefused { cause, .. } => write!(f, "the round could not be removed: {cause}"),
            Self::NoSharpEdge { .. } => write!(f, "the round's removal left no sharp edge to blend again"),
            Self::BlendRefused { cause, .. } => write!(f, "the round could not be made at the new radius: {cause}"),
            Self::Cancelled => write!(f, "cancelled"),
            Self::OutOfFuel { spent, limit } => write!(
                f,
                "stopped after spending its fuel ({spent} of {limit} work units)"
            ),
            Self::Body(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for ResizeRefusal {}

impl ResizeRefusal {
    /// `e` as a stop when it is one (a cancel or an empty tank), so that a stop is never
    /// reported as a refusal of the step it stopped.
    fn stopped(e: &Error) -> Option<Self> {
        match *e {
            Error::Cancelled => Some(Self::Cancelled),
            Error::OutOfFuel { spent, limit, .. } => Some(Self::OutOfFuel { spent, limit }),
            _ => None,
        }
    }

    /// `e` as a stop, or else as `other`.
    fn or_stopped(e: Error, other: impl FnOnce(Error) -> Self) -> Self {
        Self::stopped(&e).unwrap_or_else(|| other(e))
    }
}

/// What the edit on the copy came to.
enum Removed {
    Done { rec: RoundChain, sharp: Vec<EdgeId> },
    NotABlend(usize, NotABlendWhy),
    Refused(Vec<FaceId>, Error),
}

/// [`NotARound`] as [`NotABlendWhy`], with the pick it names (its place among the picks).
fn not_a_blend(why: &NotARound) -> (usize, NotABlendWhy) {
    match *why {
        NotARound::NoPicks => (0, NotABlendWhy::NotRound),
        NotARound::NotRound { pick } => (pick, NotABlendWhy::NotRound),
        NotARound::RadiiDiffer { pick, first, other } => {
            (pick, NotABlendWhy::RadiiDiffer { first, other })
        }
        NotARound::NoSupports { found } => (0, NotABlendWhy::NoSupports { found }),
    }
}

/// Each edge of `b` with its faces, sorted.
fn edge_faces(b: &Brep) -> solidcore::Result<BTreeMap<EdgeId, Vec<FaceId>>> {
    let mut out = BTreeMap::new();
    for &e in b.edge_list() {
        let mut fs = edge::faces(b, e, None)?;
        fs.sort_erased();
        out.insert(e, fs);
    }
    Ok(out)
}

/// What [`remove_blends`] made: the body with the round taken off, its supports run on to
/// their sharp edge.
#[derive(Debug)]
pub struct RemovedBlends {
    /// The result, a new body; its faces and edges are listed natively ([`Body::own_order`]).
    pub body: Body,
    /// The faces taken as the round, by index in the input's `order.faces`: the picks and the
    /// faces their tangent chain grew into.
    pub chain: Vec<usize>,
    /// The faces the round rolled on, by index in the input's `order.faces`.
    pub supports: Vec<usize>,
    /// The radius the round had.
    pub radius: f64,
    /// The sharp edges between the supports the removal made, by index in the result's native
    /// edge list: the edges a new round goes on.
    pub sharp: Vec<usize>,
}

/// Take off the round picked by `faces` (indices in `order.faces`, which must belong to
/// `body`), on a copy: the picks grow along tangent edges into the round's chain of one radius,
/// and the chain is removed, its supports run on to the sharp edge where they meet. The body
/// given is not changed. Rounding [`RemovedBlends::sharp`] at the round's radius gives the
/// body back ([`resize_blend`] rounds it at another).
///
/// # Errors
/// [`ResizeRefusal`]: [`ResizeRefusal::Argument`] for no face, or an index out of range or
/// repeated; [`ResizeRefusal::NotABlend`] for a pick that is no round between two faces;
/// [`ResizeRefusal::RemovalRefused`] with the kernel's typed cause;
/// [`ResizeRefusal::NoSharpEdge`]; [`ResizeRefusal::Cancelled`] and
/// [`ResizeRefusal::OutOfFuel`] when the session is cancelled or runs out of fuel;
/// [`ResizeRefusal::Body`] for a body the kernel cannot copy or read.
pub fn remove_blends(
    body: &Body,
    order: &Order,
    faces: &[usize],
) -> Result<RemovedBlends, ResizeRefusal> {
    if faces.is_empty() {
        return Err(ResizeRefusal::Argument);
    }
    let (copy, input) = body
        .copy_with_order(order)
        .map_err(|e| ResizeRefusal::or_stopped(e, ResizeRefusal::Body))?;
    let picks = each_once(&input.faces, faces).map_err(|_| ResizeRefusal::Argument)?;
    let index_of = |f: FaceId| input.faces.iter().position(|&g| g == f);
    let mut brep = copy.into_inner();
    let removed = crate::session::run_on("remove_blends", &[("brep", body)], |k| {
        let rec = match round_chain(k, &mut brep, &picks)? {
            Ok(rec) => rec,
            Err(why) => {
                let (i, why) = not_a_blend(&why);
                return Ok(Ok(Removed::NotABlend(i, why)));
            }
        };
        let before = edge_faces(&brep)?;
        let chain: Vec<FaceId> = rec.chain.iter().copied().collect();
        let editing = brep.editing_enabled();
        brep.set_editing_enabled(true);
        let done = delete_fillet_faces(k, &mut brep, &chain, None);
        brep.set_editing_enabled(editing);
        if let Err(e) = done {
            // a cancel or a stop for fuel is no refusal: the session reports it as it is
            if matches!(
                e,
                solidcore::SolidError::Cancelled { .. } | solidcore::SolidError::OutOfFuel { .. }
            ) {
                return Err(e);
            }
            if e.kind() == solidcore::error::ErrorKind::NotARemovableFillet {
                let reason = e.to_string();
                return Ok(Ok(Removed::NotABlend(
                    0,
                    NotABlendWhy::NotRemovable { reason },
                )));
            }
            // every refusal typed: the kernel's own where it states one, else its class,
            // status and statement (never a bare status)
            let cause = failure(&e).unwrap_or_else(|| Error::BlendFailed {
                class: e.kind(),
                status: e.sm_status().unwrap_or(solidcore::error::SM_ERR),
                phrase: e.to_string(),
            });
            return Ok(Ok(Removed::Refused(chain, cause)));
        }
        // the sharp edges: edges between two supports whose faces are new (the removal glues
        // the round's tangent edges into them)
        let after = edge_faces(&brep)?;
        let sharp = after
            .into_iter()
            .filter(|(e, fs)| {
                fs.len() == 2
                    && fs.iter().all(|f| rec.supports.contains(f))
                    && before.get(e) != Some(fs)
            })
            .map(|(e, _)| e)
            .collect();
        Ok(Ok(Removed::Done { rec, sharp }))
    })
    .map_err(|e| ResizeRefusal::or_stopped(e, ResizeRefusal::Body))?
    .map_err(|e| ResizeRefusal::or_stopped(e, ResizeRefusal::Body))?;
    let to_index =
        |fs: &BTreeSet<FaceId>| fs.iter().filter_map(|&f| index_of(f)).collect::<Vec<_>>();
    let (rec, sharp) = match removed {
        Removed::Done { rec, sharp } => (rec, sharp),
        Removed::NotABlend(i, why) => {
            return Err(ResizeRefusal::NotABlend {
                face: faces.get(i).copied().unwrap_or_default(),
                why,
            })
        }
        Removed::Refused(chain, cause) => {
            return Err(ResizeRefusal::RemovalRefused {
                chain: chain.into_iter().filter_map(index_of).collect(),
                cause,
            })
        }
    };
    let chain = to_index(&rec.chain);
    let supports = to_index(&rec.supports);
    if sharp.is_empty() {
        return Err(ResizeRefusal::NoSharpEdge { chain });
    }
    let sharp = sharp
        .iter()
        .filter_map(|e| brep.edge_list().iter().position(|x| x == e))
        .collect();
    Ok(RemovedBlends {
        body: Body::new(brep),
        chain,
        supports,
        radius: rec.radius,
        sharp,
    })
}

/// Change the radius of the round picked by `faces` (indices in `order.faces`, which must
/// belong to `body`) to `radius`: [`remove_blends`], then [`blend`]'s round of the sharp edges
/// at `radius`, on the same copy. The sharp body is never handed back or checked on its own;
/// the blend checks the result once. The body given is not changed.
///
/// A radius equal to the round's gives the body again, rebuilt (the same within tolerance).
///
/// # Errors
/// Those of [`remove_blends`]; [`ResizeRefusal::Argument`] also for a radius not finite,
/// positive and at most [`MAX_SIZE`]; [`ResizeRefusal::BlendRefused`] with the blend's
/// refusal; [`ResizeRefusal::Cancelled`] and [`ResizeRefusal::OutOfFuel`] from the blend too.
pub fn resize_blend(
    body: &Body,
    order: &Order,
    faces: &[usize],
    radius: f64,
) -> Result<Resized, ResizeRefusal> {
    if !(radius.is_finite() && radius > 0.0 && radius <= MAX_SIZE) {
        return Err(ResizeRefusal::Argument);
    }
    let removed = remove_blends(body, order, faces)?;
    match blend(
        &removed.body,
        Blend::Round,
        &removed.sharp,
        &[radius],
        &[],
        Corners::Filled,
    ) {
        Ok(made) => Ok(Resized {
            body: removed.body,
            chain: removed.chain,
            supports: removed.supports,
            radius: removed.radius,
            made: made.made,
        }),
        Err(e) => Err(ResizeRefusal::or_stopped(e, |cause| {
            ResizeRefusal::BlendRefused {
                chain: removed.chain,
                cause,
            }
        })),
    }
}
