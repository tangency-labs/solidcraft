//! Retain a support wire's logical seam and direction independently of native face UV order.
use super::{BoundarySupport, invalid};
use crate::forms::association::{NamedEdge, SupportRef};
use crate::forms::scx_read;
use crate::{ModelBody, ModelState, Result};
use serde::{Deserialize, Serialize};
use solidcraft_values::Vec3;
use solidcraft_values::wire::Arr;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct BoundCurve {
    edge: NamedEdge,
    /// Incident named edges identify the endpoint even after the body moves or resizes.
    start: Vec<String>,
    end: Vec<String>,
    /// Distinct endpoints with the same incident edge names are disambiguated
    /// by their named vertices in the support definition frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    endpoint_vertices: Option<[String; 2]>,
    /// A periodic edge has one vertex: retain its own normalized source-curve orientation.
    forward: bool,
    /// Closed endpoints do not identify an intrinsic parameter direction. Certify that
    /// direction from the complete rational parameterization in the source definition frame.
    intrinsic: Option<IntrinsicCurve>,
}
#[serde_with::serde_as]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct IntrinsicCurve {
    kind: String,
    degree: usize,
    /// Edge parameters normalized in the shape's complete knot domain. A native
    /// spline's knot scale can follow its size while its normalized seam stays fixed.
    /// The full shape alone does not encode a trimmed spline/polyline interval.
    interval: [f64; 2],
    knots: Vec<f64>,
    weights: Vec<f64>,
    #[serde_as(as = "Vec<Arr>")]
    points: Vec<Vec3>,
}
impl IntrinsicCurve {
    fn validate(&self) -> Result<()> {
        if self.kind.is_empty()
            || self.kind.len() > 64
            || !(1..=16).contains(&self.degree)
            || self.interval.iter().any(|v| !v.is_finite())
            || self.interval[1] <= self.interval[0]
            || !(2..=256).contains(&self.points.len())
            || self.weights.len() != self.points.len()
            || self.knots.len() != self.points.len() + self.degree + 1
            || self.knots.iter().any(|x| !x.is_finite() || !(0.0..=1.0).contains(x))
            || self.knots.windows(2).any(|w| w[0] > w[1])
            || self.weights.iter().any(|x| !x.is_finite() || *x <= 0.0)
            || self.points.iter().any(|p| !p.is_finite() || p.x.abs().max(p.y.abs()).max(p.z.abs()) > 100_000.0)
        {
            return Err(invalid("invalid intrinsic support parameterization certificate"));
        }
        Ok(())
    }
    fn capture(body: &ModelBody, curve: &crate::kernel::CurveGeometry, index: usize) -> Result<Self> {
        let inverse = crate::kernel::affine::inverse(&body.support_frame()).map_err(|_| invalid("support source transform is singular"))?;
        let inverse = scx_num::math::Affine::try_from(inverse).map_err(|_| invalid("support source transform is singular"))?;
        let view = scx_read::indexed(&body.body)?;
        let (source_curve, interval) = view.edge_curve(index).ok_or_else(|| invalid("missing intrinsic source edge"))?;
        let extent = scx_num::extent1d::Extent1d::new(interval[0], interval[1]).ok_or_else(|| invalid("invalid intrinsic knot interval"))?;
        // The rational form over the edge, as the kernel reads the edge's controls.
        let form = curve.curve.nurbs_form(extent).map_err(|_| invalid("periodic support requires a bounded exact rational parameterization"))?;
        let knots = form.curve.knots();
        if !(2..=256).contains(&form.curve.points().len()) {
            return Err(invalid("periodic support requires a bounded exact rational parameterization"));
        }
        let first = knots.first().copied().ok_or_else(|| invalid("missing intrinsic knots"))?;
        let last = knots.last().copied().ok_or_else(|| invalid("missing intrinsic knots"))?;
        if !first.is_finite() || !last.is_finite() || last <= first {
            return Err(invalid("invalid intrinsic knot interval"));
        }
        let kind = scx_read::curve_kind(source_curve).to_owned();
        let (points, weights) = crate::kernel::form_curves::rational_controls_in_frame(&form.curve, &inverse)
            .ok_or_else(|| invalid("invalid intrinsic rational control"))?;
        let out = Self {
            kind,
            degree: form.curve.degree(),
            interval: interval.map(|t| (form.map.to_form(t) - first) / (last - first)),
            knots: knots.iter().map(|x| (*x - first) / (last - first)).collect(),
            weights,
            points: points.into_iter().map(scx_read::p3).collect(),
        };
        out.validate()?;
        Ok(out)
    }
    fn follows(&self, current: &Self) -> bool {
        if self.kind != current.kind
            || self.degree != current.degree
            || !self.interval.iter().zip(current.interval).all(|(&a, b)| normalized_parameter_follows(a, b))
            || self.points.len() != current.points.len()
            || !normalized_knots_follow(&self.knots, &current.knots)
            || self.weights != current.weights
        {
            return false;
        }
        let x = |p: &Vec3| scx_num::vector3d::Point3::new(p.x, p.y, p.z);
        crate::kernel::form_curves::controls_follow(self.points.iter().map(x), current.points.iter().map(x))
    }
}
/// Knot normalization subtracts and divides native size-dependent parameters.
/// Preserve their order and exact multiplicities while allowing only a bounded
/// floating-point rounding change. This is independent of the CAD fit tolerance.
fn normalized_parameter_follows(a: f64, b: f64) -> bool {
    a.is_finite() && b.is_finite() && (a == b || (a > 0.0 && a < 1.0 && b > 0.0 && b < 1.0 && a.to_bits().abs_diff(b.to_bits()) <= 8))
}
fn normalized_knots_follow(saved: &[f64], current: &[f64]) -> bool {
    saved.len() == current.len()
        && saved.iter().zip(current).all(|(&a, &b)| (0.0..=1.0).contains(&a) && (0.0..=1.0).contains(&b) && normalized_parameter_follows(a, b))
        && saved.windows(2).zip(current.windows(2)).all(|(a, b)| a[0].total_cmp(&a[1]) == b[0].total_cmp(&b[1]))
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoundaryBinding {
    curves: Vec<BoundCurve>,
}
fn names_valid(names: &[String]) -> bool {
    !names.is_empty()
        && names.len() <= 64
        && names.windows(2).all(|w| w[0] < w[1])
        && names.iter().all(|name| !name.is_empty() && name.len() <= 4096 && !name.contains('\0'))
}
impl BoundaryBinding {
    /// The same ordered exact boundary identities and parameterization, ignoring
    /// world-space lookup hints. Hints move with an associated source; they do not
    /// turn an ordinary source recompute into a new attachment.
    pub fn same_attachment(&self, other: &Self) -> bool {
        self.curves.len() == other.curves.len()
            && self.curves.iter().zip(&other.curves).all(|(a, b)| {
                a.edge.name == b.edge.name
                    && a.start == b.start
                    && a.end == b.end
                    && a.endpoint_vertices == b.endpoint_vertices
                    && a.forward == b.forward
                    && a.intrinsic == b.intrinsic
            })
    }
    pub fn validate(&self) -> Result<()> {
        if self.curves.is_empty() || self.curves.len() > 1024 {
            return Err(invalid("support curve identity budget exceeded"));
        }
        let name_bytes = self
            .curves
            .iter()
            .flat_map(|c| std::iter::once(&c.edge.name).chain(&c.start).chain(&c.end).chain(c.endpoint_vertices.iter().flatten()))
            .try_fold(0usize, |total, name| total.checked_add(name.len()));
        if name_bytes.is_none_or(|bytes| bytes > 1_048_576) {
            return Err(invalid("support identity text budget exceeded"));
        }
        if self.curves.iter().map(|c| &c.edge.name).collect::<BTreeSet<_>>().len() != self.curves.len()
            || self.curves.iter().any(|c| {
                !names_valid(&c.start)
                    || !names_valid(&c.end)
                    || c.edge.name.is_empty()
                    || c.edge.name.len() > 4096
                    || c.edge.name.contains('\0')
                    || !c.edge.pick.is_finite()
                    || c.edge.pick.x.abs().max(c.edge.pick.y.abs()).max(c.edge.pick.z.abs()) > 100_000.0
            })
        {
            return Err(invalid("invalid named support boundary binding"));
        }
        if self.curves.iter().filter_map(|c| c.intrinsic.as_ref()).map(|c| c.points.len()).sum::<usize>() > 4096 {
            return Err(invalid("intrinsic support certificate control budget exceeded"));
        }
        for curve in &self.curves {
            match &curve.endpoint_vertices {
                Some([a, b])
                    if curve.start == curve.end
                        && a != b
                        && curve.intrinsic.is_none()
                        && [a, b].iter().all(|name| !name.is_empty() && name.len() <= 4096 && !name.contains('\0')) => {}
                None if (curve.start == curve.end) == curve.intrinsic.is_some() => {}
                _ => return Err(invalid("invalid support endpoint certificate")),
            }
            if let Some(intrinsic) = &curve.intrinsic {
                intrinsic.validate()?;
            }
        }
        Ok(())
    }
    pub fn transform_picks(&mut self, matrix: &crate::Mat) {
        for curve in &mut self.curves {
            curve.edge.pick = crate::apply_point(matrix, curve.edge.pick);
        }
    }
    pub(crate) fn remap_names(&mut self, features: &BTreeMap<u64, u64>, bodies: &BTreeMap<String, String>) {
        for curve in &mut self.curves {
            curve.edge.name = crate::remap_topology(&curve.edge.name, features, bodies);
            for name in curve.start.iter_mut().chain(&mut curve.end) {
                *name = crate::remap_topology(name, features, bodies);
            }
            curve.start.sort();
            curve.end.sort();
            if let Some(vertices) = &mut curve.endpoint_vertices {
                for name in vertices {
                    *name = crate::remap_topology(name, features, bodies);
                }
            }
        }
    }
    /// Whether `body` is small enough for its edges to be named: asked before they are.
    fn check_identity_budget(body: &ModelBody) -> Result<()> {
        let view = scx_read::indexed(&body.body)?;
        if view.vertex_count() > 100_000 || view.edge_count() > 100_000 {
            return Err(invalid("support edge identity budget exceeded"));
        }
        Ok(())
    }
    pub(crate) fn capture(body: &ModelBody, support: &BoundarySupport) -> Result<Self> {
        Self::check_identity_budget(body)?;
        Self::capture_named(body, support, &crate::naming::edge_names(body), crate::naming::vertex_names)
    }
    /// The binding as [`Self::capture`] makes it, in the names `saved` is written in: the ones the
    /// body's faces give today, or the ones their numbers gave where it was saved with those.
    fn capture_as(saved: &Self, body: &ModelBody, support: &BoundarySupport) -> Result<Self> {
        Self::check_identity_budget(body)?;
        let names = crate::naming::edge_name_index(body);
        let by_numbers = !names.by_numbers.is_empty() && saved.curves.iter().any(|c| names.by_numbers.contains(&c.edge.name));
        if !by_numbers {
            return Self::capture(body, support);
        }
        Self::capture_named(body, support, &names.by_numbers, |body| crate::naming::vertex_name_index(body).by_numbers.clone())
    }
    fn capture_named(
        body: &ModelBody,
        support: &BoundarySupport,
        names: &[String],
        named_vertices: impl Fn(&ModelBody) -> Vec<String>,
    ) -> Result<Self> {
        // Existing topological names are the same contract ordinary named edge references use.
        // Curve positions never choose which source edge a persisted binding follows.
        let view = scx_read::indexed(&body.body)?;
        if names.len() != view.edge_count() {
            return Err(invalid("support names disagree with exact edge identities"));
        }
        // Keep indices while visiting the body: cloning long names into every
        // incident vertex would multiply untrusted record storage before validation.
        let mut vertices: Vec<Vec<usize>> = vec![Vec::new(); view.vertex_count()];
        for index in 0..view.edge_count() {
            for vertex in scx_read::edge_vertices(&view, index).ok_or_else(|| invalid("support edge has no endpoint"))? {
                let key = vertices.get_mut(vertex as usize).ok_or_else(|| invalid("support edge has no endpoint"))?;
                if !key.contains(&index) {
                    if key.len() >= 64 {
                        return Err(invalid("support endpoint identity budget exceeded"));
                    }
                    key.push(index);
                }
            }
        }
        let mut vertex_names = None;
        let mut identity_bytes = 0usize;
        let mut endpoint_key = |vertex: u32| -> Result<Vec<String>> {
            let indices = vertices.get(vertex as usize).ok_or_else(|| invalid("missing support endpoint identity"))?;
            let mut key = Vec::with_capacity(indices.len());
            for &index in indices {
                let name = names.get(index).ok_or_else(|| invalid("missing support endpoint name"))?;
                identity_bytes = identity_bytes.checked_add(name.len()).ok_or_else(|| invalid("support identity text budget overflow"))?;
                if name.len() > 4096 || identity_bytes > 1_048_576 {
                    return Err(invalid("support identity text budget exceeded"));
                }
                key.push(name.clone());
            }
            key.sort();
            Ok(key)
        };
        let curves = support
            .indices
            .iter()
            .zip(&support.curves)
            .map(|(&index, curve)| {
                if index >= view.edge_count() {
                    return Err(invalid("missing exact bound edge"));
                }
                let interval = view.edge_curve(index).ok_or_else(|| invalid("missing exact bound edge"))?.1;
                let forward = if curve.range == interval {
                    true
                } else if curve.range == [interval[1], interval[0]] {
                    false
                } else {
                    return Err(invalid("support curve interval lost its edge orientation"));
                };
                let vertices = scx_read::edge_vertices(&view, index).ok_or_else(|| invalid("support edge has no endpoint"))?;
                let start = vertices[usize::from(!forward)];
                let end = vertices[usize::from(forward)];
                let start_key = endpoint_key(start)?;
                let end_key = endpoint_key(end)?;
                let intrinsic = (start == end).then(|| IntrinsicCurve::capture(body, curve, index)).transpose()?;
                let endpoint_vertices = if start != end && start_key == end_key {
                    let names = match &mut vertex_names {
                        Some(names) => names,
                        None => {
                            let inverse = crate::mat_inverse(&body.support_frame()).ok_or_else(|| invalid("support source transform is singular"))?;
                            let local = crate::ModelState::default().body_in_frame(body, &inverse)?;
                            vertex_names.insert(named_vertices(&local))
                        }
                    };
                    Some([start, end].map(|id| names.get(id as usize).cloned().unwrap_or_default()))
                } else {
                    None
                };
                Ok(BoundCurve {
                    edge: NamedEdge {
                        name: names.get(index).cloned().ok_or_else(|| invalid("missing support edge name"))?,
                        pick: curve.at(0.5).ok_or_else(|| invalid("support edge cannot be evaluated"))?.0,
                    },
                    start: start_key,
                    end: end_key,
                    endpoint_vertices,
                    forward,
                    intrinsic,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let out = Self { curves };
        out.validate()?;
        Ok(out)
    }
    fn apply(&self, current: &Self, support: &BoundarySupport, body: &ModelBody) -> Result<BoundarySupport> {
        self.validate()?;
        current.validate()?;
        if self.curves.len() != current.curves.len() {
            return Err(invalid("named support boundary changed its curve count; reattach the support"));
        }
        let order = self
            .curves
            .iter()
            .map(|saved| {
                let index = current
                    .curves
                    .iter()
                    .position(|now| now.edge.name == saved.edge.name)
                    .ok_or_else(|| invalid(format!("named support edge `{}` is missing; reattach the support", saved.edge.name)))?;
                let now = current.curves.get(index).ok_or_else(|| invalid("missing current support identity"))?;
                let reverse = if saved.start != saved.end {
                    if saved.start == now.start && saved.end == now.end {
                        false
                    } else if saved.start == now.end && saved.end == now.start {
                        true
                    } else {
                        return Err(invalid("named support endpoint topology changed; reattach the support"));
                    }
                } else {
                    if now.start != saved.start || now.end != saved.end {
                        return Err(invalid("support endpoint topology changed; reattach the support"));
                    }
                    if let Some([a, b]) = &saved.endpoint_vertices {
                        let Some([first, last]) = &now.endpoint_vertices else {
                            return Err(invalid("open support edge no longer has two distinct vertices; reattach the support"));
                        };
                        if a == first && b == last {
                            false
                        } else if a == last && b == first {
                            true
                        } else {
                            return Err(invalid("named support endpoint vertices changed; reattach the support"));
                        }
                    } else {
                        // Older two-edge bindings could retain an intrinsic
                        // certificate for an open edge. Use that certificate
                        // for legacy replay, even though new records name
                        // the endpoints directly.
                        let legacy;
                        let intrinsic = if now.endpoint_vertices.is_some() {
                            let curve = support.curves.get(index).ok_or_else(|| invalid("missing current support curve"))?;
                            let edge = *support.indices.get(index).ok_or_else(|| invalid("missing current support edge"))?;
                            legacy = IntrinsicCurve::capture(body, curve, edge)?;
                            Some(&legacy)
                        } else {
                            now.intrinsic.as_ref()
                        };
                        if !saved.intrinsic.as_ref().zip(intrinsic).is_some_and(|(old, new)| old.follows(new)) {
                            return Err(invalid("support intrinsic parameterization changed; reattach the support"));
                        }
                        saved.forward != now.forward
                    }
                };
                Ok((index, reverse))
            })
            .collect::<Result<Vec<_>>>()?;
        support.reordered(&order)
    }
}
impl SupportRef {
    pub fn resolve_bound(
        &self,
        state: &ModelState,
        adjacent_faces: bool,
        binding: Option<&BoundaryBinding>,
    ) -> Result<(BoundarySupport, BoundaryBinding)> {
        let support = self.resolve_with(state, adjacent_faces)?;
        let body = state.body(self.body()).ok_or_else(|| invalid("named support body is missing"))?;
        match binding {
            Some(binding) => Ok((binding.apply(&BoundaryBinding::capture_as(binding, body, &support)?, &support, body)?, binding.clone())),
            None => {
                let current = BoundaryBinding::capture(body, &support)?;
                Ok((support, current))
            }
        }
    }
    pub(crate) fn bind_support(&self, state: &ModelState, support: &BoundarySupport) -> Result<BoundaryBinding> {
        BoundaryBinding::capture(state.body(self.body()).ok_or_else(|| invalid("named support body is missing"))?, support)
    }
}
impl crate::walk::Walk for BoundaryBinding {
    fn walk_refs<'a>(&'a self, _f: &mut dyn FnMut(crate::walk::RefItem<'a>)) {}
    fn walk_refs_mut<'a>(&'a mut self, _f: &mut dyn FnMut(crate::walk::RefItemMut<'a>)) {}
    fn walk_geometry<'a>(&'a self, f: &mut dyn FnMut(crate::walk::GeoItem<'a>)) {
        for curve in &self.curves {
            f(crate::walk::Geo::Pos(&curve.edge.pick));
        }
    }
    fn walk_geometry_mut<'a>(&'a mut self, f: &mut dyn FnMut(crate::walk::GeoItemMut<'a>)) {
        for curve in &mut self.curves {
            f(crate::walk::Geo::Pos(&mut curve.edge.pick));
        }
    }
}
