//! Not upstream: recognising a constant-radius round on a body with no history, for changing its
//! radius ([`round_chain`]).
//!
//! A face is a round when it lies on a cylinder, a torus or (at a corner of rounds) a sphere,
//! read through [`BlendQuadric::from_surface`], and meets at least two faces that are not rounds
//! of its radius tangentially (the removal's 2 degrees): its supports. The picks grow along
//! tangent edges into the faces of the same radius beside them, so a round picked in the middle
//! of a tangent chain takes the chain. They grow only across an edge that crosses both rounds
//! (their cross sections meet there). Across an edge along a round, a round of the same radius
//! is a face it rolls on (a round on a round): a support.

use std::collections::{BTreeSet, HashMap};

use crate::blend::fillet_exact::{BlendQuadric, QuadricKind};
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::surface::surface::SurfaceKind;
use crate::topology::{edge, face, Brep, EdgeId, FaceId};

/// The tangency of a round to its supports and to the next round of its chain: 2 degrees, the
/// fillet removal's own.
pub const TANGENT_DEG: f64 = 2.0;

/// Two radii are one when they differ by no more than this part of the larger (or of 1).
const SAME_RADIUS: f64 = 1e-6;

/// A round [`round_chain`] recognised.
#[derive(Clone, Debug, PartialEq)]
pub struct RoundChain {
    /// Its radius: a cylinder's, a torus's tube, a sphere's.
    pub radius: f64,
    /// The picks and the faces of the same radius joined to them by tangent edges.
    pub chain: BTreeSet<FaceId>,
    /// The faces beside the chain tangentially that are not of it.
    pub supports: BTreeSet<FaceId>,
}

/// Why the picks are not a round [`round_chain`] recognises.
#[derive(Clone, Debug, PartialEq)]
pub enum NotARound {
    /// No picks.
    NoPicks,
    /// The pick at this place in the picks has no constant radius.
    NotRound {
        /// Its place among the picks.
        pick: usize,
    },
    /// The pick at this place in the picks differs in radius from the first.
    RadiiDiffer {
        /// Its place among the picks.
        pick: usize,
        /// The first pick's radius.
        first: f64,
        /// Its radius.
        other: f64,
    },
    /// The chain meets fewer than two faces tangentially: a hole, a shaft or a boss's side, not
    /// a round between two faces.
    NoSupports {
        /// How many it meets.
        found: usize,
    },
}

/// The radius of face `f` of `b` when it lies on a cylinder, a torus (its tube), a sphere or a
/// ball's patch;
/// `None` for another surface, or a surface of one of those kinds off the quadric read off it.
///
/// # Errors
/// Those of the face's surface, tolerance and domain.
pub fn round_radius(k: &Kernel, b: &Brep, f: FaceId) -> Result<Option<f64>> {
    let Some(s) = face::p2::surface(b, f)? else {
        return Ok(None);
    };
    // a ball's patch (the corner where rounds meet) is on its sphere by construction
    if let SurfaceKind::BallPatch(patch) = s.kind() {
        return Ok(Some(patch.radius()));
    }
    let tol = face::p2::tolerance(b, f)?.max(1e-9);
    let Ok(q) = BlendQuadric::from_surface(k, s, s.natural_uv_domain_with_nurb(k)?.mid(), tol)
    else {
        return Ok(None);
    };
    Ok(match q.kind {
        QuadricKind::Cylinder | QuadricKind::Sphere => Some(q.radius),
        QuadricKind::Torus => Some(q.tube),
        _ => None,
    })
}

/// The sine of the most an edge between two rounds of one radius may lean off their cross
/// section and still join them into one chain: 2 degrees, the removal's tangency.
pub(crate) const SECTION_SINE: f64 = 0.034_899_496_702_500_97;

/// The unit direction along the round on quadric `q` at `at`, the way its rails run: a cylinder's
/// axis, a cone's ruling, a torus's circle about its axis. `None` for a sphere, which has none,
/// for the other kinds, and at a point with no one way along (on a torus's axis, at an apex).
pub(crate) fn along_round(q: &BlendQuadric, at: Point3) -> Option<Vec3> {
    match q.kind {
        QuadricKind::Cylinder => Some(q.dir),
        QuadricKind::Cone => (at - q.point).unitize().ok(),
        QuadricKind::Torus => q.dir.cross(at - q.point).unitize().ok(),
        _ => None,
    }
}

/// Whether an edge of face `f` of `b`, through `at` with unit tangent `t`, runs across the round
/// `f` is (along its cross section, where a chain of rounds goes on into the next round) rather
/// than along it (a rail, where the round rolls on a face). A cylinder's cross section is square
/// to its axis, a torus's tube's lies in a plane through its axis; a sphere or a ball's patch is
/// all cross section.
///
/// # Errors
/// Those of the face's surface, tolerance and domain.
fn crosses_round(k: &Kernel, b: &Brep, f: FaceId, at: Point3, t: Vec3) -> Result<bool> {
    let Some(s) = face::p2::surface(b, f)? else {
        return Ok(false);
    };
    if let SurfaceKind::BallPatch(_) = s.kind() {
        return Ok(true);
    }
    let tol = face::p2::tolerance(b, f)?.max(1e-9);
    let Ok(q) = BlendQuadric::from_surface(k, s, s.natural_uv_domain_with_nurb(k)?.mid(), tol)
    else {
        return Ok(false);
    };
    Ok(match q.kind {
        QuadricKind::Sphere => true,
        // (on a torus's axis there is no way along it, so no rail through it)
        QuadricKind::Cylinder | QuadricKind::Torus => {
            along_round(&q, at).is_none_or(|along| t.dot(along).abs() <= SECTION_SINE)
        }
        _ => false,
    })
}

/// Whether edge `e` between faces `f` and `g` of `b`, both rounds of one radius, joins them into
/// one chain: it crosses both rounds (their cross sections meet along it). Along either one it
/// is a rail, and the other round is a face it rolls on (a round on a round): a support, not the
/// chain. Read at the edge's middle.
///
/// # Errors
/// Those of the edge's curve and the faces' surfaces.
fn joins_chain(k: &Kernel, b: &Brep, e: EdgeId, f: FaceId, g: FaceId) -> Result<bool> {
    let Some(curve) = b.edge(e)?.curve.as_ref() else {
        return Ok(false);
    };
    let d = curve.evaluate(k, edge::interval(b, e)?.mid(), 1, false, true)?;
    let (Some(&at), Some(&dt)) = (d.first(), d.get(1)) else {
        return Ok(false);
    };
    let Ok(t) = dt.unitize() else {
        return Ok(false);
    };
    Ok(crosses_round(k, b, f, at, t)? && crosses_round(k, b, g, at, t)?)
}

/// Whether two radii are one.
#[must_use]
pub fn same_radius(a: f64, b: f64) -> bool {
    (a - b).abs() <= SAME_RADIUS * a.abs().max(b.abs()).max(1.0)
}

/// The round `picks` of `b` belong to ([`RoundChain`]), or why they are none ([`NotARound`]).
/// `b` is taken mutably only because the tangency test may build missing UV trims.
///
/// # Errors
/// Those of the surface reads and the tangency test.
pub fn round_chain(
    k: &Kernel,
    b: &mut Brep,
    picks: &[FaceId],
) -> Result<std::result::Result<RoundChain, NotARound>> {
    let mut radius = None;
    for (pick, &f) in picks.iter().enumerate() {
        let Some(r) = round_radius(k, b, f)? else {
            return Ok(Err(NotARound::NotRound { pick }));
        };
        match radius {
            None => radius = Some(r),
            Some(first) if !same_radius(first, r) => {
                return Ok(Err(NotARound::RadiiDiffer {
                    pick,
                    first,
                    other: r,
                }))
            }
            Some(_) => {}
        }
    }
    let Some(radius) = radius else {
        return Ok(Err(NotARound::NoPicks));
    };
    let mut chain: BTreeSet<FaceId> = picks.iter().copied().collect();
    let mut supports = BTreeSet::new();
    let mut visit: Vec<FaceId> = picks.to_vec();
    let mut tangent: HashMap<EdgeId, bool> = HashMap::new();
    while let Some(f) = visit.pop() {
        for e in face::p4::edges(b, f, None, false, None)? {
            let faces = edge::faces(b, e, None)?;
            let Some(&g) = faces.iter().find(|&&g| g != f) else {
                continue;
            };
            if chain.contains(&g) {
                continue;
            }
            let is_tangent = if let Some(&t) = tangent.get(&e) {
                t
            } else {
                let t = edge::is_tangent_edge(k, b, e, TANGENT_DEG, false)?;
                tangent.insert(e, t);
                t
            };
            if !is_tangent {
                continue;
            }
            if round_radius(k, b, g)?.is_some_and(|r| same_radius(r, radius))
                && joins_chain(k, b, e, f, g)?
            {
                chain.insert(g);
                supports.remove(&g);
                visit.push(g);
            } else {
                supports.insert(g);
            }
        }
    }
    if supports.len() < 2 {
        return Ok(Err(NotARound::NoSupports {
            found: supports.len(),
        }));
    }
    Ok(Ok(RoundChain {
        radius,
        chain,
        supports,
    }))
}
