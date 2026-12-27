//! Exact topological removal of construction-induced planar subdivisions.
//! Shared edge identity and complete construction lineage select the edges; scx joins the faces
//! either side of each of them (`Draft::merge_faces_across`), every other edge kept.
use super::Body;
use crate::{KernelError, Result, guard};
use solidcraft_values::Vec3;
use std::collections::BTreeSet;
use std::sync::Arc;

/// Points along an edge (ends and three inside).
fn edge_points(e: scx_brep::Edge<'_>) -> Vec<Vec3> {
    let scx_brep::EdgeShape::Curve { curve, interval } = e.shape() else { return Vec::new() };
    let (t0, t1) = (interval.min(), interval.max());
    (0..=4).map(|k| curve.point(t0 + (t1 - t0) * k as f64 / 4.0)).map(|p| Vec3::new(p.x, p.y, p.z)).filter(|p| p.is_finite()).collect()
}

fn failed(e: impl crate::Cause) -> KernelError {
    KernelError::step_failure("planar regularization", e)
}

impl Body {
    pub(crate) fn regularize_certified_planar_faces(self) -> Result<Self> {
        if self.regularization_protected {
            return Ok(self);
        }
        let Some(sources) = self.face_sources() else { return Ok(self) };
        if sources.len() > 16_384 || self.paint().is_some_and(|p| !p.faces.is_empty()) {
            return Ok(self);
        }
        let split_points = self.split_keep().iter().try_fold(0usize, |sum, line| sum.checked_add(line.len()));
        let Some(split_points) = split_points.filter(|n| *n <= 65_536) else { return Ok(self) };
        let result = guard("certified planar topology regularization", || {
            if self.face_count() != sources.len() {
                return Ok(None);
            }
            let actual = super::planar_sources::actual_planes(&self)?;
            let at = super::planar_sources::Resolution::of(&self);
            let valid: Vec<_> = actual
                .iter()
                .zip(sources)
                .map(|(actual, s)| {
                    s.as_ref()
                        .and_then(super::planar_sources::certified_plane)
                        .filter(|p| actual.is_some_and(|actual| super::planar_sources::same_support(p, &actual, at)))
                })
                .collect();
            let held = self.scx_held()?;
            let brep = held.brep();
            // The edges between two faces of one shell on one certified plane, from one source,
            // off every authored split line.
            let mut eligible = Vec::new();
            let mut identity = 16_000_000usize;
            let mut work = 2_000_000usize;
            for e in brep.edges() {
                let fins: Vec<_> = e.fins().collect();
                let [fa, fb] = fins.as_slice() else { continue };
                let (Some(a), Some(b)) = (held.ids().face_index(fa.face), held.ids().face_index(fb.face)) else { continue };
                let sides = |f: scx_brep::FaceId| brep.face(f).map(|f| f.record().sides);
                if a == b || sides(fa.face) != sides(fb.face) {
                    continue;
                }
                let (Some(Some(pa)), Some(Some(pb))) = (valid.get(a), valid.get(b)) else { continue };
                if pa != pb {
                    continue;
                }
                let (Some(Some(sa)), Some(Some(sb))) = (sources.get(a), sources.get(b)) else { continue };
                let Some(cost) = super::planar_sources::descriptor_cost(sa)
                    .and_then(|a| super::planar_sources::descriptor_cost(sb).and_then(|b| a.checked_add(b)))
                else {
                    continue;
                };
                let Some(left) = identity.checked_sub(cost) else { return Ok(None) };
                identity = left;
                if sa != sb {
                    continue;
                }
                let Some(cost) = split_points.checked_mul(6).and_then(|n| n.checked_add(1)) else { return Ok(None) };
                let Some(left) = work.checked_sub(cost) else { return Ok(None) };
                work = left;
                if crate::heal::on_split_line(&edge_points(e), self.split_keep()) {
                    continue;
                }
                eligible.push(e.id());
            }
            if eligible.is_empty() {
                return Ok(None);
            }
            let doc = scx_brep::Document::default();
            let mut draft = brep.edit();
            let mut merged = false;
            for e in eligible {
                // An edge an earlier merge took with it, or a pair scx leaves apart, stays.
                if draft.merge_faces_across(e, &BTreeSet::new(), &doc).is_ok() {
                    merged = true;
                }
            }
            if !merged {
                return Ok(None);
            }
            // The join only tidies a body that is whole without it. Where it is refused, the body
            // stays as the operation made it, with its faces' sources. A crash or a stop is no
            // refusal: it fails the operation.
            let joined = draft
                .finish(&doc)
                .map_err(|e| failed(format!("{e:?}")))
                .and_then(|(out, changes)| crate::scx::made(out, &changes, &[held]).map_err(failed));
            let made = match joined {
                Ok(made) => made,
                Err(e) if crate::watch::stopped() || matches!(e.peeled(), KernelError::Internal(_) | KernelError::Stopped(_)) => return Err(e),
                Err(e) => {
                    log::debug!("faces of one plane left apart: {e}");
                    return Ok(None);
                }
            };
            let body = Body::held(made);
            let h = match body.kernel_history(Some(&[&self])) {
                Some(Ok(h)) => h,
                Some(Err(e)) => return Err(e),
                None => return Ok(None),
            };
            // Each face keeps the source of the first face it is made of.
            let mut metadata = 2_000_000usize;
            let mut output = Vec::with_capacity(h.faces.len());
            for f in &h.faces {
                let members: Vec<usize> =
                    f.origins.iter().filter_map(|o| if let crate::history::FaceOrigin::Face { face, .. } = o { Some(*face) } else { None }).collect();
                let source = members.iter().min().and_then(|m| sources.get(*m)).cloned().flatten();
                if let Some(s) = &source {
                    let Some(cost) = super::planar_sources::descriptor_cost(s) else { return Ok(None) };
                    let Some(left) = metadata.checked_sub(cost) else { return Ok(None) };
                    metadata = left;
                }
                output.push(source);
            }
            let body = body
                .with_color(self.color())
                .with_paint(self.paint().cloned())
                .with_split_lines(self.split_lines().cloned())
                .with_face_sources(Some(Arc::new(output)))
                .with_checked_history(Some(h), &crate::record::counts(&[&self]));
            // Over the operands of the operation that made `self`, as `self`'s history is.
            let history = crate::boolean_record::through(&body, 0, self.history());
            Ok(Some(Body { history: history.map(Arc::new), ..body }))
        })?;
        Ok(result.unwrap_or(self))
    }
}
