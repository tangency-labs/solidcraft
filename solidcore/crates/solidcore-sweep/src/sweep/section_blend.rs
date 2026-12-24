//! The kernel's multi-section blend with the frames of a section held by position or read
//! across a multi-face edge chain, which read a body's topology and so sit above the kernel's
//! geometry.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`section_positions`] | (none; a section held by position alone, at the chain's stations) |
//! | [`chain_frames_outward`] | (none; the frames leaving each edge of a chain outward, for a blend between chains) |

pub use solidcore_kernel::sweep::section_blend::*;

use crate::math::{Point3, Vec3};
use crate::{Kernel, Result, SolidError};

const OP_POSITIONS: &str = "sweep::section_blend::section_positions";
const OP_CHAIN_FRAMES: &str = "sweep::section_blend::chain_frames_outward";

/// The frames of a cross-section held by position alone (an interior section, or an end at G0):
/// the chain `chain` of `b` at the stations [`section_frames`] puts on it (the same walk, the
/// same arc lengths), one frame at each, leaving along `leave` made a unit vector, with no bend.
/// No face is read, so `leave` may lie in none.
///
/// # Errors
/// `InvalidInput` for a station count outside [`MIN_STATIONS`] ..= [`MAX_STATIONS`], a `leave`
/// that is not finite or has no length, or a chain that is empty or does not join; those of the
/// chain's lengths and evaluations.
pub fn section_positions(
    k: &Kernel,
    b: &crate::topology::Brep,
    chain: &[crate::topology::EdgeId],
    leave: Vec3,
    stations: usize,
) -> Result<Vec<SectionFrame>> {
    let invalid = |reason| SolidError::invalid_input(OP_POSITIONS, reason);
    if !(MIN_STATIONS..=MAX_STATIONS).contains(&stations) {
        return Err(invalid("a section's frames take 2 to 257 stations"));
    }
    if !(leave.x.is_finite() && leave.y.is_finite() && leave.z.is_finite()) {
        return Err(invalid("a leave direction that is not finite"));
    }
    let leave = leave
        .unitize()
        .map_err(|_| invalid("a leave direction of no length"))?;
    Ok(walk_chain(k, b, chain)?
        .station_points(k, stations)?
        .into_iter()
        .map(|p| SectionFrame {
            p,
            leave,
            bend: Vec3::ZERO,
            bend_change: Vec3::ZERO,
        })
        .collect())
}

/// One station along an edge chain for [`chain_frames_outward`]: which edge of the chain it
/// lies on, its point on that edge, and the paired point on the opposite boundary (used only
/// where two or more faces bound an edge, to choose the face whose outward direction runs
/// furthest towards the opposite boundary).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChainStation {
    /// Index of the edge in the chain slice.
    pub chain_edge: usize,
    /// The station point on that edge.
    pub point: Point3,
    /// The paired station point on the opposite boundary.
    pub toward_point: Point3,
}

/// The outward frames of an edge chain at caller-chosen stations (which may span several faces,
/// such as the two halves of a cylinder wall, and may close back on themselves): at each
/// station, the support face's shape is read along the face's own outward direction across the
/// edge there (`-evaluate_binormal`), so the blend continues each face past its edge without
/// depending on a global midpoint chord.
///
/// - Where only one face bounds a chain edge (an open sheet or tube rim), that face is chosen
///   unambiguously even if the opposite boundary lies directly along the face's normal or shares
///   the same centroid.
/// - Where two or more faces bound a chain edge, the face whose outward direction averages the
///   largest alignment with the local chord (`toward_point - point`) across the edge's stations
///   is chosen; ties break in favour of a face bounding more edges of the chain.
/// - A station sitting on a vertex shared by two chain edges whose primary face cannot be read
///   at that corner falls back to the adjacent chain edge's face.
///
/// # Errors
/// `InvalidInput` for an empty chain, fewer than two stations, an out-of-range edge index, a
/// non-finite station point, an edge with no bounding face or no curve, or a surface singular at
/// a station; those of the topology queries, binormals, projections and evaluations.
#[allow(clippy::too_many_lines)] // chain face selection and station evaluation in sequence
pub fn chain_frames_outward(
    k: &Kernel,
    b: &crate::topology::Brep,
    chain: &[crate::topology::EdgeId],
    closed: bool,
    stations: &[ChainStation],
) -> Result<Vec<SectionFrame>> {
    use crate::geom::tol::{zone_tol_3d, SmallTopoType};
    use crate::query::brep::LazyBrep;
    use crate::topology::{edge, edgeuse::p1 as eu, face};
    use std::collections::BTreeMap;

    let invalid = |reason| SolidError::invalid_input(OP_CHAIN_FRAMES, reason);
    let finite_pt = |p: Point3| p.x.is_finite() && p.y.is_finite() && p.z.is_finite();

    if chain.is_empty() {
        return Err(invalid("an empty chain"));
    }
    if stations.len() < MIN_STATIONS {
        return Err(invalid("a section's frames take at least 2 stations"));
    }
    for s in stations {
        if s.chain_edge >= chain.len() {
            return Err(invalid("a station's edge is past the chain"));
        }
        if !(finite_pt(s.point) && finite_pt(s.toward_point)) {
            return Err(invalid("a station point that is not finite"));
        }
    }

    let mut lazy = LazyBrep::from(b);
    let mut edge_faces: Vec<Vec<crate::topology::FaceId>> = Vec::new();
    let mut face_chain_count: BTreeMap<crate::topology::FaceId, usize> = BTreeMap::new();
    for &e in chain {
        k.check_cancelled(OP_CHAIN_FRAMES)?;
        let mut faces: Vec<crate::topology::FaceId> = Vec::new();
        for u in edge::edgeuses(lazy.get(), e, None, None)? {
            if let Some(f) = eu::face(lazy.get(), u)? {
                if !faces.contains(&f) {
                    faces.push(f);
                }
            }
        }
        if faces.is_empty() {
            return Err(invalid("no face bounds a chain edge"));
        }
        for &f in &faces {
            *face_chain_count.entry(f).or_insert(0) += 1;
        }
        edge_faces.push(faces);
    }

    let mut support_faces: Vec<crate::topology::FaceId> = Vec::new();
    for (ci, (&e, faces)) in chain.iter().zip(&edge_faces).enumerate() {
        k.check_cancelled(OP_CHAIN_FRAMES)?;
        if faces.len() == 1 {
            let sole = *faces
                .first()
                .ok_or_else(|| invalid("no face bounds a chain edge"))?;
            support_faces.push(sole);
            continue;
        }
        // Multiple faces bound this edge: pick the face whose outward direction aligns best with
        // the local chords to the paired stations on this edge (ties favour faces bounding more
        // edges of the chain).
        let mut best: Option<(f64, usize, crate::topology::FaceId)> = None;
        for &f in faces {
            let mut sum = 0.0;
            let mut count = 0usize;
            for s in stations {
                if s.chain_edge != ci {
                    continue;
                }
                let Ok(dir) = (s.toward_point - s.point).unitize() else {
                    continue;
                };
                let Some(near) = crate::query::edge::closest_point(k, lazy.get(), e, s.point)?
                else {
                    continue;
                };
                if let Ok(w) = outward_in(k, &mut lazy, e, f, near.parameter) {
                    sum += w.dot(dir);
                    count += 1;
                }
            }
            let score = if count > 0 {
                #[allow(clippy::cast_precision_loss)] // station count on one edge
                {
                    sum / (count as f64)
                }
            } else {
                let ivl = edge::interval(lazy.get(), e)?;
                let mid_t = ivl.evaluate(0.5);
                let curve = edge::evaluation_curve(lazy.get(), e)?
                    .ok_or_else(|| invalid("a chain edge without a curve"))?;
                let p_mid = curve.evaluate_point(k, mid_t)?;
                let mut nearest: Option<(f64, Point3)> = None;
                for s in stations {
                    let d = s.point.distance(p_mid);
                    if nearest.is_none_or(|(best_d, _)| d < best_d) {
                        nearest = Some((d, s.toward_point));
                    }
                }
                match nearest.and_then(|(_, tp)| (tp - p_mid).unitize().ok()) {
                    Some(dir) => outward_in(k, &mut lazy, e, f, mid_t)?.dot(dir),
                    None => 0.0,
                }
            };
            let shared = face_chain_count.get(&f).copied().unwrap_or(0);
            let better = match best {
                None => true,
                Some((best_score, best_shared, _)) => {
                    score > best_score + 1e-9
                        || ((score - best_score).abs() <= 1e-9 && shared > best_shared)
                }
            };
            if better {
                best = Some((score, shared, f));
            }
        }
        let (_, _, face) = best.ok_or_else(|| invalid("no face bounds a chain edge"))?;
        support_faces.push(face);
    }

    let zone = zone_tol_3d(k, SmallTopoType::NormalSize);
    let eval_on = |lazy: &mut LazyBrep<'_>,
                   e_idx: usize,
                   point: Point3,
                   require_near: bool|
     -> Result<SectionFrame> {
        let e = *chain
            .get(e_idx)
            .ok_or_else(|| invalid("a station's edge is past the chain"))?;
        let f = *support_faces
            .get(e_idx)
            .ok_or_else(|| invalid("no face bounds a chain edge"))?;
        let near = crate::query::edge::closest_point(k, lazy.get(), e, point)?
            .ok_or_else(|| invalid("a station does not project onto its chain edge"))?;
        if require_near {
            let reach = edge::tolerance(lazy.get(), e)? + zone;
            if near.distance > reach {
                return Err(invalid("a station does not lie on the adjacent edge"));
            }
        }
        let w = outward_in(k, lazy, e, f, near.parameter)?;
        let surf = face::p2::surface(lazy.get(), f)?
            .ok_or_else(|| invalid("the support face has no surface"))?;
        // Leaving outward, the shape read is the face's own, on its side of the edge.
        let curve = edge::evaluation_curve(lazy.get(), e)?
            .ok_or_else(|| invalid("a chain edge without a curve"))?;
        let ivl = edge::interval(lazy.get(), e)?;
        let along_in_edge = along_in_edge(k, &curve, &ivl, near.parameter);
        frame_at(k, surf, point, w, SpanSide::Material { along_in_edge })
    };

    let mut out = Vec::new();
    let count = chain.len();
    for s in stations {
        k.check_cancelled(OP_CHAIN_FRAMES)?;
        match eval_on(&mut lazy, s.chain_edge, s.point, false) {
            Ok(frame) => out.push(frame),
            Err(first_err) => {
                let before = s
                    .chain_edge
                    .checked_sub(1)
                    .or_else(|| closed.then(|| count.saturating_sub(1)));
                let after = (s.chain_edge + 1 < count)
                    .then_some(s.chain_edge + 1)
                    .or_else(|| closed.then_some(0));
                let mut fallback = None;
                for adj in [before, after].into_iter().flatten() {
                    if adj == s.chain_edge {
                        continue;
                    }
                    if let Ok(frame) = eval_on(&mut lazy, adj, s.point, true) {
                        fallback = Some(frame);
                        break;
                    }
                }
                match fallback {
                    Some(frame) => out.push(frame),
                    None => return Err(first_err),
                }
            }
        }
    }
    Ok(out)
}

/// Face `f`'s direction out across edge `e` at parameter `t`: the binormal of `f`'s first use of
/// `e`, reversed, reading `brep` lazily so shared callers stay read-only unless a cache needs a
/// private copy.
fn outward_in(
    k: &Kernel,
    brep: &mut crate::query::brep::LazyBrep<'_>,
    e: crate::topology::EdgeId,
    f: crate::topology::FaceId,
    t: f64,
) -> Result<Vec3> {
    use crate::topology::{edge, edgeuse};
    let mut found = None;
    for u in edge::edgeuses(brep.get(), e, None, None)? {
        if edgeuse::p1::face(brep.get(), u)? == Some(f) {
            found = Some(u);
            break;
        }
    }
    let u = found.ok_or_else(|| {
        SolidError::invalid_input(
            OP_CHAIN_FRAMES,
            "a chain edge its support face does not use",
        )
    })?;
    let into = edgeuse::p3::evaluate_binormal_in(
        k,
        brep,
        u,
        t,
        true,
        edgeuse::BinormalOptions::default(),
    )?
    .eval;
    Ok(-into.binormal)
}
