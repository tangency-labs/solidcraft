//! Change the radius of a constant-radius round on a body with no history: the round is
//! recognised from its faces, removed (its supports run on to their sharp edge) and blended
//! again at the new radius, as one edit on a copy.
//!
//! - **Recognition.** A picked face is a round when it lies on a cylinder or a torus (or, at a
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

use std::collections::{BTreeMap, BTreeSet, HashMap};

use solidcore::blend::fillet_exact::{BlendQuadric, QuadricKind};
use solidcore::blend::fillet_removal::delete_fillet_faces;
use solidcore::topology::face::p4 as face4;
use solidcore::topology::{edge, Brep, EdgeId, FaceId};
use solidcore::Kernel;

use super::{blend, each_once, failure, Blend, Corners, MAX_SIZE};
use crate::body::Body;
use crate::{Error, Order};

/// The tangency of a round to its supports and to the next round of its chain: 2 degrees, the
/// removal's own.
const TANGENT_DEG: f64 = 2.0;

/// Two radii are one when they differ by no more than this part of the larger (or of 1).
const SAME_RADIUS: f64 = 1e-6;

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

/// Why a picked face is not a round [`resize_blend`] resizes.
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

/// A refusal of [`resize_blend`].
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
    /// The body could not be copied or read.
    Body(Error),
}

impl std::fmt::Display for ResizeRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Argument => write!(f, "resize blend: no face, a face index out of range or repeated, or a radius out of range"),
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
            Self::Body(e) => write!(f, "resize blend: {e}"),
        }
    }
}

impl std::error::Error for ResizeRefusal {}

/// A round's radius: a cylinder's, a torus's tube, a sphere's.
fn round_radius(k: &Kernel, b: &Brep, f: FaceId) -> solidcore::Result<Option<f64>> {
    let Some(s) = solidcore::topology::face::p2::surface(b, f)? else {
        return Ok(None);
    };
    let tol = solidcore::topology::face::p2::tolerance(b, f)?.max(1e-9);
    let q = match BlendQuadric::from_surface(k, s, s.natural_uv_domain_with_nurb(k)?.mid(), tol) {
        Ok(q) => q,
        // a surface of a quadric's kind not on the quadric read off it: no round
        Err(_) => return Ok(None),
    };
    Ok(match q.kind {
        QuadricKind::Cylinder | QuadricKind::Sphere => Some(q.radius),
        QuadricKind::Torus => Some(q.tube),
        _ => None,
    })
}

fn same_radius(a: f64, b: f64) -> bool {
    (a - b).abs() <= SAME_RADIUS * a.abs().max(b.abs()).max(1.0)
}

/// The round a pick belongs to: the faces of one radius joined to the picks by tangent edges,
/// and the faces beside them tangentially that are not of the chain (its supports).
struct Recognised {
    radius: f64,
    chain: BTreeSet<FaceId>,
    supports: BTreeSet<FaceId>,
}

/// Recognise the round of `picks` on `b`. `Err(Ok(..))` is a refusal naming the pick (by its
/// place in `picks`).
fn recognise(
    k: &Kernel,
    b: &mut Brep,
    picks: &[FaceId],
) -> solidcore::Result<std::result::Result<Recognised, (usize, NotABlendWhy)>> {
    let mut radius = None;
    for (i, &f) in picks.iter().enumerate() {
        let Some(r) = round_radius(k, b, f)? else {
            return Ok(Err((i, NotABlendWhy::NotRound)));
        };
        match radius {
            None => radius = Some(r),
            Some(first) if !same_radius(first, r) => {
                return Ok(Err((i, NotABlendWhy::RadiiDiffer { first, other: r })))
            }
            Some(_) => {}
        }
    }
    let Some(radius) = radius else {
        return Ok(Err((0, NotABlendWhy::NotRound)));
    };
    let mut chain: BTreeSet<FaceId> = picks.iter().copied().collect();
    let mut supports = BTreeSet::new();
    let mut visit: Vec<FaceId> = picks.to_vec();
    let mut tangent: HashMap<EdgeId, bool> = HashMap::new();
    while let Some(f) = visit.pop() {
        for e in face4::edges(b, f, None, false, None)? {
            let faces = edge::faces(b, e, None)?;
            let Some(&g) = faces.iter().find(|&&g| g != f) else {
                continue;
            };
            if chain.contains(&g) {
                continue;
            }
            let is_tangent = match tangent.get(&e) {
                Some(&t) => t,
                None => {
                    let t = edge::is_tangent_edge(k, b, e, TANGENT_DEG, false)?;
                    tangent.insert(e, t);
                    t
                }
            };
            if !is_tangent {
                continue;
            }
            if round_radius(k, b, g)?.is_some_and(|r| same_radius(r, radius)) {
                chain.insert(g);
                supports.remove(&g);
                visit.push(g);
            } else {
                supports.insert(g);
            }
        }
    }
    if supports.len() < 2 {
        return Ok(Err((
            0,
            NotABlendWhy::NoSupports {
                found: supports.len(),
            },
        )));
    }
    Ok(Ok(Recognised {
        radius,
        chain,
        supports,
    }))
}

/// Each edge of `b` with its faces, sorted.
fn edge_faces(b: &Brep) -> solidcore::Result<BTreeMap<EdgeId, Vec<FaceId>>> {
    let mut out = BTreeMap::new();
    for &e in b.edge_list() {
        let mut fs = edge::faces(b, e, None)?;
        fs.sort();
        out.insert(e, fs);
    }
    Ok(out)
}

/// Change the radius of the round picked by `faces` (indices in `order.faces`, which must
/// belong to `body`) to `radius`, as one edit on a copy: the picks grow along tangent edges into
/// the round's chain of one radius, the chain is removed (its supports run on to their sharp
/// edge), and the sharp edge is rounded at `radius`. The body given is not changed.
///
/// A radius equal to the round's gives the body again, rebuilt (the same within tolerance).
///
/// # Errors
/// [`ResizeRefusal`]: [`ResizeRefusal::Argument`] for no face, an index out of range or
/// repeated, or a radius not finite, positive and at most [`MAX_SIZE`];
/// [`ResizeRefusal::NotABlend`] for a pick that is no round between two faces;
/// [`ResizeRefusal::RemovalRefused`] with the kernel's typed cause;
/// [`ResizeRefusal::NoSharpEdge`]; [`ResizeRefusal::BlendRefused`] with the blend's refusal;
/// [`ResizeRefusal::Body`] for a body the kernel cannot copy or read.
pub fn resize_blend(
    body: &Body,
    order: &Order,
    faces: &[usize],
    radius: f64,
) -> std::result::Result<Resized, ResizeRefusal> {
    if faces.is_empty() || !(radius.is_finite() && radius > 0.0 && radius <= MAX_SIZE) {
        return Err(ResizeRefusal::Argument);
    }
    let (copy, input) = body.copy_with_order(order).map_err(ResizeRefusal::Body)?;
    let picks = each_once(&input.faces, faces).map_err(|_| ResizeRefusal::Argument)?;
    let index_of = |f: FaceId| input.faces.iter().position(|&g| g == f);
    let mut brep = copy.into_inner();
    // recognise and remove, on the copy
    enum Removed {
        Done { rec: Recognised, sharp: Vec<EdgeId> },
        NotABlend(usize, NotABlendWhy),
        Refused(Vec<FaceId>, Error),
    }
    let removed = crate::session::run_on("resize_blend", &[("brep", body)], |k| {
        let rec = match recognise(k, &mut brep, &picks)? {
            Ok(rec) => rec,
            Err((i, why)) => return Ok(Ok(Removed::NotABlend(i, why))),
        };
        let before = edge_faces(&brep)?;
        let chain: Vec<FaceId> = rec.chain.iter().copied().collect();
        let editing = brep.editing_enabled();
        brep.set_editing_enabled(true);
        let done = delete_fillet_faces(k, &mut brep, &chain, None);
        brep.set_editing_enabled(editing);
        if let Err(e) = done {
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
        // the sharp edges: edges between two supports that were not there before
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
    .map_err(ResizeRefusal::Body)?
    .map_err(ResizeRefusal::Body)?;
    let to_index =
        |fs: &BTreeSet<FaceId>| fs.iter().filter_map(|&f| index_of(f)).collect::<Vec<_>>();
    let (rec, sharp) = match removed {
        Removed::Done { rec, sharp } => (rec, sharp),
        Removed::NotABlend(i, why) => {
            return Err(ResizeRefusal::NotABlend {
                face: faces[i.min(faces.len() - 1)],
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
    let edges: Vec<usize> = sharp
        .iter()
        .filter_map(|e| brep.edge_list().iter().position(|x| x == e))
        .collect();
    let sharp_body = Body::new(brep);
    match blend(
        &sharp_body,
        Blend::Round,
        &edges,
        &[radius],
        &[],
        Corners::Filled,
    ) {
        Ok(made) => Ok(Resized {
            body: sharp_body,
            chain,
            supports,
            radius: rec.radius,
            made: made.made,
        }),
        Err(cause) => Err(ResizeRefusal::BlendRefused { chain, cause }),
    }
}
