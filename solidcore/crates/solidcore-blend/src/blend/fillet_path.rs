//! Measure intermediate radii on the trimmed edges of a variable fillet.
//!
//! The radius law supplies the traversal order and spline intervals. This
//! layer can also query the body for arc lengths and closest points.

use super::fillet_law::{FilletLaw, RadiusSpan};
use crate::geom::extent1d::Extent1d;
use crate::kernel::Kernel;
use crate::query::api_queries::{curve_arc_length, curve_point_at_arc_length, edge_closest_point};
use crate::topology::edge as topo_edge;
use crate::topology::{Brep, EdgeId};
use crate::{Result, SolidError, Vec3};

const OP_CHAIN: &str = "blend::fillet_executive::FilletLaw::chain_of_radii";

/// The trimmed edges of a variable fillet, in traversal order. Physical lengths
/// locate a station, while each span maps it into the joined radius spline.
pub struct RadiusPath<'a> {
    body: &'a Brep,
    members: Vec<RadiusMember>,
    length: f64,
}

struct RadiusMember {
    edge: EdgeId,
    span: RadiusSpan,
    offset: f64,
    length: f64,
}

impl<'a> RadiusPath<'a> {
    /// Measure one edge (including a closed rim) or an open tangent chain.
    ///
    /// # Errors
    /// The kernel cannot read the trimmed curves or measure their lengths.
    pub fn measure(
        k: &Kernel,
        body: &'a Brep,
        edges: &[EdgeId],
        start: Vec3,
    ) -> Result<Option<Self>> {
        let spans = if let &[edge] = edges {
            let Some(curve) = &body.edge(edge)?.curve else {
                return Ok(None);
            };
            let range = topo_edge::interval(body, edge)?;
            let a = curve.evaluate_point(k, range.min())?;
            let b = curve.evaluate_point(k, range.max())?;
            vec![RadiusSpan {
                index: 0,
                reversed: b.distance(start) < a.distance(start),
                interval: [0.0, 1.0],
                short_proof: false,
            }]
        } else if let Some(spans) = FilletLaw::chain_spans(k, body, edges, start)? {
            spans
        } else {
            return Ok(None);
        };
        let mut members = Vec::new();
        let mut offset = 0.0;
        for span in spans {
            let Some(&edge) = edges.get(span.index) else {
                return Ok(None);
            };
            let Some(curve) = &body.edge(edge)?.curve else {
                return Ok(None);
            };
            let length = curve_arc_length(k, curve, &topo_edge::interval(body, edge)?)?;
            if !(length.is_finite() && length > 0.0) {
                return Ok(None);
            }
            members.push(RadiusMember {
                edge,
                span,
                offset,
                length,
            });
            offset += length;
        }
        Ok(Some(Self {
            body,
            members,
            length: offset,
        }))
    }

    /// Total arc length from the chosen start.
    pub fn length(&self) -> f64 {
        self.length
    }

    /// Arc length to the nearest foot on the trimmed path. Snap a shared
    /// vertex to the join, so only the two outer ends are out of range.
    ///
    /// # Errors
    /// Those of projecting onto an edge or measuring the partial curve.
    pub fn project(&self, k: &Kernel, point: Vec3, tolerance: f64) -> Result<f64> {
        let mut best = None;
        let mut gap = f64::INFINITY;
        for member in &self.members {
            let foot = edge_closest_point(k, self.body, member.edge, point)?;
            if foot.closest.distance < gap {
                gap = foot.closest.distance;
                best = Some((member, foot));
            }
        }
        let (member, foot) = best.ok_or_else(|| {
            SolidError::invalid_input(OP_CHAIN, "no closest point on the fillet path")
        })?;
        let curve = self
            .body
            .edge(member.edge)?
            .curve
            .as_ref()
            .ok_or_else(|| SolidError::invalid_input(OP_CHAIN, "missing edge curve"))?;
        let interval = topo_edge::interval(self.body, member.edge)?;
        let (lo, hi) = (interval.min(), interval.max());
        let (first, last) = if member.span.reversed {
            (hi, lo)
        } else {
            (lo, hi)
        };
        let along = if foot.closest.point.distance(curve.evaluate_point(k, first)?) <= tolerance {
            0.0
        } else if foot.closest.point.distance(curve.evaluate_point(k, last)?) <= tolerance {
            member.length
        } else {
            let t = foot.parameter;
            curve_arc_length(
                k,
                curve,
                &Extent1d::from_min_max(t.min(first), t.max(first)),
            )?
        };
        Ok(member.offset + along)
    }

    /// Map an interior distance to its radius spline coordinate. A smooth law
    /// runs by arc length. A slope break uses the edge's native parameter.
    ///
    /// # Errors
    /// Those of locating the point at the requested arc length.
    pub fn fraction(&self, k: &Kernel, distance: f64, smooth: bool) -> Result<Option<f64>> {
        if !(distance > 0.0 && distance < self.length) {
            return Ok(None);
        }
        let Some(m) = self
            .members
            .iter()
            .find(|m| distance <= m.offset + m.length)
        else {
            return Ok(None);
        };
        let [from, to] = m.span.interval;
        if distance == m.offset + m.length {
            return Ok(Some(to));
        }
        let local = distance - m.offset;
        let u = if smooth {
            local / m.length
        } else {
            let Some(curve) = &self.body.edge(m.edge)?.curve else {
                return Ok(None);
            };
            let range = topo_edge::interval(self.body, m.edge)?;
            let t = curve_point_at_arc_length(k, curve, &range, m.span.reversed, local)?.parameter;
            if m.span.reversed {
                (range.max() - t) / range.length()
            } else {
                (t - range.min()) / range.length()
            }
        };
        Ok(Some(from + (to - from) * u))
    }
}
