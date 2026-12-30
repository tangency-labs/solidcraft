//! Derived guide routing on the native quilt, preserving original rim provenance.
use super::*;
use crate::forms::scx_read::{self, Rec, RecEdge};
use crate::forms::selection_guides::{DisplayGuide, DisplayGuidePoint, mesh_with_guides};
use crate::kernel::GuidedMesh;
use kernel::history::{BodyHistory, EdgeOrigin, History};
use solidcraft_kernel::curves::pcurve_eval;

fn unsupported(reason: &str) -> DocError {
    invalid(format!("not supported yet: co-sampled Surface quilt: {reason}"))
}

struct Atlas<'a> {
    rec: Rec<'a>,
    source_edges: Vec<Option<usize>>,
    surfaces: Vec<kernel::FaceGeometry>,
    domains: Vec<scx_read::Domain>,
}
#[derive(Clone, Copy)]
struct Node {
    face: usize,
    uv: [f64; 2],
    point: Vec3,
    anchor: Option<DisplayGuidePoint>,
}

#[cfg(test)]
pub(in crate::forms) fn display(
    patch: &kernel::Body,
    open: &kernel::Body,
    source: &kernel::Body,
    edges: &[[usize; 2]],
    rim: &QuiltRim,
    samples: &[Vec<Vec3>],
    tolerance: f64,
) -> Result<GuidedMesh> {
    display_routed(patch, open, source, edges, rim, samples, tolerance).map(|display| display.sampled)
}
pub(super) struct RoutedDisplay {
    pub sampled: GuidedMesh,
    pub exact: super::super::NativeGuides,
}
pub(super) fn display_routed(
    patch: &kernel::Body,
    open: &kernel::Body,
    source: &kernel::Body,
    edges: &[[usize; 2]],
    rim: &QuiltRim,
    samples: &[Vec<Vec3>],
    tolerance: f64,
) -> Result<RoutedDisplay> {
    let (pieces, groups) = route(patch, open, source, edges, rim, samples)?;
    let mut sampled = mesh_with_guides(patch, &kernel::MeshTolerance::chord(tolerance.min(0.05)), &pieces)?;
    let mut guides = Vec::with_capacity(groups.len());
    for group in &groups {
        let mut curve = Vec::new();
        for id in group {
            let piece = sampled.guides.get(*id).ok_or_else(|| unsupported("lost a routed guide piece"))?;
            let first = *piece.first().ok_or_else(|| unsupported("empty routed guide piece"))?;
            if let Some(&last) = curve.last() {
                if last != first {
                    return Err(unsupported("adjacent charts did not retain one canonical station"));
                }
                curve.extend(piece.iter().skip(1).copied());
            } else {
                curve.extend(piece.iter().copied());
            }
        }
        guides.push(curve);
    }
    sampled.guides = guides;
    let routes = edges
        .iter()
        .zip(groups)
        .map(|(&edge, group)| {
            let pieces = group
                .into_iter()
                .map(|id| pieces.get(id).cloned().ok_or_else(|| unsupported("lost exact routed guide piece")))
                .collect::<Result<_>>()?;
            Ok(super::super::NativeGuide { edge, pieces })
        })
        .collect::<Result<_>>()?;
    Ok(RoutedDisplay { sampled, exact: super::super::NativeGuides { body: patch.clone(), edges: routes } })
}

fn route(
    patch: &kernel::Body,
    open: &kernel::Body,
    source: &kernel::Body,
    edges: &[[usize; 2]],
    rim: &QuiltRim,
    samples: &[Vec<Vec3>],
) -> Result<(Vec<DisplayGuide>, Vec<Vec<usize>>)> {
    if edges.len() != samples.len() || patch.face_count() > 64 || edges.len() > 544 {
        return Err(unsupported("guide/chart budget exhausted"));
    }
    let surfaces = (0..patch.face_count()).map(|face| kernel::face_geometry(patch, face)).collect::<kernel::Result<Vec<_>>>()?;
    let domains: Vec<_> = surfaces.iter().map(|face| scx_read::domain(&face.surface)).collect();
    if domains.iter().any(|domain| domain.range.iter().any(Option::is_none) || domain.period.iter().any(Option::is_some)) {
        return Err(unsupported("requires bounded nonperiodic native charts"));
    }
    let patch_history = patch.history().ok_or_else(|| unsupported("missing patch rim history over the open source"))?;
    let open_history = open.history().ok_or_else(|| unsupported("missing open rim history over the original source"))?;
    let source_edges = rim_sources(patch, open, source, patch_history, open_history)?;
    let atlas = Atlas { rec: scx_read::rec(patch)?, source_edges, surfaces, domains };
    let mut pieces = Vec::new();
    let mut groups = Vec::with_capacity(edges.len());
    let mut trace_budget = 4096usize;
    for (&edge, samples) in edges.iter().zip(samples) {
        let mut group = Vec::new();
        if let Some((start, span)) = rim.arc(edge)? {
            atlas.perimeter(source, rim, edge, start, span, &mut pieces, &mut group)?;
        } else {
            let mut nodes = Vec::with_capacity(samples.len());
            for (index, &point) in samples.iter().enumerate() {
                let control = if index == 0 {
                    Some(edge[0])
                } else if index + 1 == samples.len() {
                    Some(edge[1])
                } else {
                    None
                };
                let anchor = control.map(|control| atlas.fixed_station(source, rim, control)).transpose()?.flatten();
                nodes.push(match anchor {
                    Some(anchor) => atlas.anchored(point, anchor)?,
                    None => atlas.identify(point)?,
                });
            }
            for pair in nodes.windows(2) {
                let (a, b) = (
                    *pair.first().ok_or_else(|| unsupported("missing guide station"))?,
                    *pair.get(1).ok_or_else(|| unsupported("missing next guide station"))?,
                );
                atlas.trace(a, b, 0, &mut trace_budget, &mut pieces, &mut group)?;
            }
        }
        groups.push(group);
    }
    Ok((pieces, groups))
}

/// Identity comes only from the two operations' checked edge origins. A native
/// record round trip may round a homogeneous coefficient; it must still retain
/// the source's own parameter basis and bounded interval through both steps.
pub(in crate::forms) fn rim_sources(
    patch: &kernel::Body,
    open: &kernel::Body,
    source: &kernel::Body,
    patch_history: &History,
    open_history: &History,
) -> Result<Vec<Option<usize>>> {
    patch_history.check(patch, &[open])?;
    open_history.check(open, &[source])?;
    let origin = |history: &History, id: usize| -> Result<usize> {
        let entry = history.edges.get(id).ok_or_else(|| unsupported("missing native rim edge origin"))?;
        let [EdgeOrigin::Edge { operand: 0, edge }] = entry.origins.as_slice() else {
            return Err(unsupported("native rim requires one original operand edge"));
        };
        Ok(*edge)
    };
    let (patch, open, source) = (scx_read::rec(patch)?, scx_read::rec(open)?, scx_read::rec(source)?);
    patch
        .edges
        .iter()
        .enumerate()
        .map(|(id, edge)| {
            if edge.uses.len() != 1 {
                return Ok(None);
            }
            let open_id = origin(patch_history, id)?;
            let source_id = origin(open_history, open_id)?;
            let middle = open.edges.get(open_id).ok_or_else(|| unsupported("missing open rim edge"))?;
            let original = source.edges.get(source_id).ok_or_else(|| unsupported("missing original rim edge"))?;
            if !retained_parameters(original, middle) || !retained_parameters(middle, edge) {
                return Err(unsupported("native rim history changed its original intrinsic parameterization"));
            }
            Ok(Some(source_id))
        })
        .collect()
}

/// This certifies a parameter correspondence AFTER history chose the edge; it
/// never associates nearby curves. Identical positive weights and knots retain
/// the same oriented rational basis. Only xyz coefficient roundoff from native
/// homogeneous -> Euclidean -> homogeneous record conversion is accepted.
/// A division and multiplication convert each coefficient; the fixed relative
/// eight-epsilon bound covers small native record conversions, independently
/// of fitting tolerance. It never chooses the edge's identity.
pub(in crate::forms) fn retained_parameters(original: &RecEdge<'_>, edge: &RecEdge<'_>) -> bool {
    if !original.interval.iter().chain(&edge.interval).all(|value| value.is_finite())
        || original.interval[0] >= original.interval[1]
        || edge.interval[0] >= edge.interval[1]
        || edge.interval[0] < original.interval[0]
        || edge.interval[1] > original.interval[1]
    {
        return false;
    }
    let (Some(a), Some(b)) = (original.curve, edge.curve) else { return false };
    if a == b {
        return true;
    }
    let (scx_curve::Curve::Nurbs(a), scx_curve::Curve::Nurbs(b)) = (a, b) else { return false };
    let (Some(a_points), Some(a_weights), Some(b_points), Some(b_weights)) = (a.weighted_points(), a.weights(), b.weighted_points(), b.weights())
    else {
        return false;
    };
    a.knots() == b.knots()
        && a.knots().iter().all(|value| value.is_finite())
        && a_points.len() >= 2
        && a_points.len() == b_points.len()
        && a_weights.len() == a_points.len()
        && b_weights.len() == b_points.len()
        && a_points.iter().zip(a_weights).zip(b_points.iter().zip(b_weights)).all(|((a, &aw), (b, &bw))| {
            aw.is_finite()
                && aw > 0.0
                && aw == bw
                && a.iter().zip(b).all(|(&a, &b)| a.is_finite() && b.is_finite() && (a - b).abs() <= 8.0 * f64::EPSILON * a.abs().max(b.abs()))
        })
}

fn push(pieces: &mut Vec<DisplayGuide>, group: &mut Vec<usize>, face: usize, points: Vec<DisplayGuidePoint>) -> Result<()> {
    if points.windows(2).all(|pair| pair[0] == pair[1]) {
        return Ok(());
    }
    if let Some(&id) = group.last()
        && let Some(piece) = pieces.get_mut(id)
        && piece.face as usize == face
        && piece.points.last() == points.first()
    {
        piece.points.extend(points.into_iter().skip(1));
        return Ok(());
    }
    if pieces.len() >= 20_000 {
        return Err(unsupported("routed piece budget exhausted"));
    }
    group.push(pieces.len());
    pieces.push(DisplayGuide { face: u32::try_from(face).map_err(|_| unsupported("face index overflow"))?, points });
    Ok(())
}

impl Atlas<'_> {
    /// Subdivide a derived display path when one sample interval crosses more
    /// than one chart sector. Identity at joins always comes from native edges
    /// or a certified shared native vertex, never from a nearby trim guess.
    fn trace(&self, a: Node, b: Node, depth: u8, budget: &mut usize, pieces: &mut Vec<DisplayGuide>, group: &mut Vec<usize>) -> Result<()> {
        if a.face == b.face {
            return push(pieces, group, a.face, vec![self.station(a)?, self.station(b)?]);
        }
        let record = &self.rec;
        let adjacent = record
            .edges
            .iter()
            .filter(|edge| edge.uses.iter().any(|use_| use_.face as usize == a.face) && edge.uses.iter().any(|use_| use_.face as usize == b.face))
            .count();
        if adjacent == 1 {
            if let Ok((edge, parameter)) = self.transition(a, b) {
                let seam = DisplayGuidePoint::Edge { edge, parameter };
                push(pieces, group, a.face, vec![self.station(a)?, seam])?;
                return push(pieces, group, b.face, vec![seam, self.station(b)?]);
            }
        } else if adjacent == 0
            && let Some((left, right)) = self.vertex_transition(a, b)?
        {
            push(pieces, group, a.face, vec![self.station(a)?, left])?;
            return push(pieces, group, b.face, vec![right, self.station(b)?]);
        }
        if depth >= 16 {
            return Err(unsupported("chart tracing exceeded its bounded subdivision depth"));
        }
        *budget = budget.checked_sub(1).ok_or_else(|| unsupported("chart tracing exhausted its station budget"))?;
        let query = a.point * 0.5 + b.point * 0.5;
        let mut candidates = Vec::with_capacity(self.surfaces.len());
        for face in 0..self.surfaces.len() {
            let node = self.project(face, query, None)?;
            candidates.push((node.point.dist(query), node));
        }
        let &(distance, best) =
            candidates.iter().min_by(|a, b| a.0.total_cmp(&b.0)).ok_or_else(|| unsupported("no finite chart tracing projection"))?;
        for &(other_distance, other) in &candidates {
            let error =
                4.0 * self.rounding(best)?.max(self.rounding(other)?) + 64.0 * f64::EPSILON * (query.len() + best.point.len() + other.point.len());
            if (distance - other_distance).abs() <= error && best.point.dist(other.point) > error {
                return Err(unsupported("chart tracing has equally close distinct surface branches"));
            }
        }
        let middle = self.identify(best.point)?;
        if middle.point == a.point || middle.point == b.point {
            return Err(unsupported("chart tracing cannot make finite progress"));
        }
        self.trace(a, middle, depth + 1, budget, pieces, group)?;
        self.trace(middle, b, depth + 1, budget, pieces, group)
    }
    fn vertex_transition(&self, a: Node, b: Node) -> Result<Option<(DisplayGuidePoint, DisplayGuidePoint)>> {
        let record = &self.rec;
        let vertices = |face: usize| -> Result<std::collections::BTreeSet<u32>> {
            let face = record.faces.get(face).ok_or_else(|| unsupported("missing vertex transition face"))?;
            let mut out = std::collections::BTreeSet::new();
            for use_ in face.loops.iter().flatten() {
                let edge = record.edges.get(use_.edge as usize).ok_or_else(|| unsupported("missing vertex transition edge"))?;
                out.extend(edge.vertices);
            }
            Ok(out)
        };
        let (left, right) = (vertices(a.face)?, vertices(b.face)?);
        let common: Vec<_> = left.intersection(&right).copied().collect();
        let [vertex] = common.as_slice() else { return Ok(None) };
        let native = record.vertices.get(*vertex as usize).ok_or_else(|| unsupported("missing transition vertex"))?;
        let point = Vec3::new(native[0], native[1], native[2]);
        let (left, right, query) = self.transition_feet(a, b)?;
        let bound = 16.0 * f64::EPSILON.sqrt() * a.point.dist(b.point) + 4.0 * self.rounding(left)?.max(self.rounding(right)?);
        if left.point.dist(point) > bound || right.point.dist(point) > bound || left.point.dist(right.point) > bound {
            return Ok(None);
        }
        // Distant sectors can both clamp to their common centre while an
        // intervening chart is actually closer to this off-centre query. That
        // requires tracing those sectors, not a shortcut through the vertex.
        let vertex_distance = point.dist(query);
        for face in 0..self.surfaces.len() {
            let candidate = self.project(face, query, None)?;
            let distance = candidate.point.dist(query);
            if distance + bound < vertex_distance || distance <= vertex_distance + bound && candidate.point.dist(point) > bound {
                return Ok(None);
            }
        }
        Ok(Some((self.vertex_station(a.face, *vertex)?, self.vertex_station(b.face, *vertex)?)))
    }
    fn vertex_station(&self, face: usize, vertex: u32) -> Result<DisplayGuidePoint> {
        let record = &self.rec;
        let source = record.vertices.get(vertex as usize).ok_or_else(|| unsupported("missing canonical transition vertex"))?;
        let point = Vec3::new(source[0], source[1], source[2]);
        let face_record = record.faces.get(face).ok_or_else(|| unsupported("missing transition vertex face"))?;
        let mut candidates = Vec::new();
        for use_ in face_record.loops.iter().flatten() {
            let edge = record.edges.get(use_.edge as usize).ok_or_else(|| unsupported("missing incident transition edge"))?;
            for (endpoint, &id) in edge.vertices.iter().enumerate() {
                if id == vertex {
                    let parameter = edge.interval[endpoint];
                    let uv = use_.pcurve.and_then(|c| pcurve_eval(c, parameter)).ok_or_else(|| unsupported("transition vertex pcurve failed"))?;
                    candidates.push((uv, DisplayGuidePoint::Edge { edge: use_.edge, parameter }));
                }
            }
        }
        let &(uv, station) = candidates.first().ok_or_else(|| unsupported("transition vertex is not incident to its chart"))?;
        if candidates.iter().any(|&(other, _)| other != uv) {
            return Err(unsupported("transition vertex has ambiguous chart coordinates"));
        }
        let surface = self.surfaces.get(face).ok_or_else(|| unsupported("missing transition vertex chart"))?;
        let node = Node { face, uv, point: scx_read::surface_point(&surface.surface, uv[0], uv[1]), anchor: Some(station) };
        if node.point.dist(point) > self.rounding(node)? {
            return Err(unsupported("transition vertex pcurve disagrees with its canonical position"));
        }
        Ok(station)
    }
    fn transition_feet(&self, a: Node, b: Node) -> Result<(Node, Node, Vec3)> {
        let (mut low, mut high) = (0.0, 1.0);
        let (mut left, mut right) = (a, b);
        let mut query = a.point;
        for _ in 0..56 {
            let t = 0.5 * (low + high);
            query = a.point * (1.0 - t) + b.point * t;
            left = self.project(a.face, query, Some(left.uv))?;
            right = self.project(b.face, query, Some(right.uv))?;
            if left.point.dist(query) <= right.point.dist(query) {
                low = t;
            } else {
                high = t;
            }
        }
        Ok((left, right, query))
    }
    /// All incident guides reuse the immutable logical control's ORIGINAL rim
    /// parameter. Projecting its world position back through a chart would lose
    /// this identity by a rounding step and create conflicting fixed UV nodes.
    fn fixed_station(&self, source: &kernel::Body, rim: &QuiltRim, control: usize) -> Result<Option<DisplayGuidePoint>> {
        let Some(&fraction) = rim.coordinates.get(&control) else { return Ok(None) };
        let coordinate = rim.support.coordinate(fraction)?;
        let (source_id, parameter) = rim.support.original_parameter(&coordinate)?;
        let source = scx_read::rec(source)?;
        let original = source.edges.get(source_id).ok_or_else(|| unsupported("missing fixed control source curve"))?;
        let record = &self.rec;
        let mut candidates = Vec::new();
        for (id, edge) in record
            .edges
            .iter()
            .enumerate()
            .filter(|(id, edge)| edge.uses.len() == 1 && self.source_edges.get(*id).copied().flatten() == Some(source_id))
        {
            if let Some(parameter) = rim_parameter(original, parameter, edge.interval) {
                candidates.push((id, parameter));
            }
        }
        let &(first, parameter) = candidates.first().ok_or_else(|| unsupported("fixed control has no original native rim interval"))?;
        if candidates.len() > 1 {
            let vertex = |id: usize, t| -> Option<u32> { record.edges.get(id)?.vertex_at(t) };
            let first_vertex = vertex(first, parameter).ok_or_else(|| unsupported("fixed control has ambiguous native rim intervals"))?;
            if candidates.iter().any(|&(id, t)| vertex(id, t) != Some(first_vertex)) {
                return Err(unsupported("fixed control intervals do not share its original native vertex"));
            }
        }
        Ok(Some(DisplayGuidePoint::Edge { edge: u32::try_from(first).map_err(|_| unsupported("edge index overflow"))?, parameter }))
    }
    fn anchored(&self, point: Vec3, anchor: DisplayGuidePoint) -> Result<Node> {
        let DisplayGuidePoint::Edge { edge, parameter } = anchor else {
            return Err(unsupported("fixed control anchor requires a native edge"));
        };
        let native = self.rec.edges.get(edge as usize).ok_or_else(|| unsupported("missing anchored edge"))?;
        let [use_] = native.uses.as_slice() else { return Err(unsupported("fixed rim anchor requires one outer face")) };
        let face = use_.face as usize;
        let record = self.rec.faces.get(face).ok_or_else(|| unsupported("missing anchored face"))?;
        let mut uses = record.loops.iter().flatten().filter(|use_| use_.edge == edge);
        let use_ = uses.next().ok_or_else(|| unsupported("missing anchored pcurve"))?;
        if uses.next().is_some() {
            return Err(unsupported("ambiguous anchored pcurve"));
        }
        let uv = use_.pcurve.and_then(|c| pcurve_eval(c, parameter)).ok_or_else(|| unsupported("anchored pcurve failed"))?;
        let surface = self.surfaces.get(face).ok_or_else(|| unsupported("missing anchored chart"))?;
        let on = scx_read::surface_point(&surface.surface, uv[0], uv[1]);
        let mut node = Node { face, uv, point: on, anchor: Some(anchor) };
        if !point.is_finite() || point.dist(on) > self.rounding(node)? {
            return Err(unsupported("fixed logical control disagrees with its original native rim station"));
        }
        node.point = point;
        Ok(node)
    }
    fn perimeter(
        &self,
        source: &kernel::Body,
        rim: &QuiltRim,
        logical: [usize; 2],
        start: f64,
        span: f64,
        pieces: &mut Vec<DisplayGuide>,
        group: &mut Vec<usize>,
    ) -> Result<()> {
        let record = &self.rec;
        let source_rec = scx_read::rec(source)?;
        let mut native = Vec::new();
        let mut stations: Vec<Station> = rim.stations(logical)?.into_iter().map(|t| (t, None)).collect();
        for (id, edge) in record.edges.iter().enumerate().filter(|(_, edge)| edge.uses.len() == 1) {
            let source_id = self.source_edges.get(id).copied().flatten().ok_or_else(|| unsupported("missing outer edge's original source"))?;
            rim.support
                .original_coordinate(source_id, edge.interval[0])
                .map_err(|_| unsupported("outer quilt edge does not belong to its original support rim"))?;
            native.push((id, source_id));
            for &parameter in &edge.interval {
                let coordinate = rim.support.original_coordinate(source_id, parameter)?;
                let fraction = rim.support.fraction(&coordinate)?;
                let distance = if span > 0.0 { (fraction - start).rem_euclid(1.0) } else { -(start - fraction).rem_euclid(1.0) };
                let t = distance / span;
                if t > 0.0 && t < 1.0 {
                    stations.push((t, Some((source_id, parameter))));
                }
            }
        }
        if stations.len() > 4096 {
            return Err(unsupported("fixed rim station budget exhausted"));
        }
        merge_stations(&mut stations, span);
        let coordinate_at = |t: f64| -> Result<(usize, f64)> {
            let fraction = if t == 0.0 {
                *rim.coordinates.get(&logical[0]).ok_or_else(|| unsupported("missing original rim start control"))?
            } else if t == 1.0 {
                *rim.coordinates.get(&logical[1]).ok_or_else(|| unsupported("missing original rim end control"))?
            } else {
                (start + t * span).rem_euclid(1.0)
            };
            let coordinate = rim.support.coordinate(fraction)?;
            rim.support.original_parameter(&coordinate)
        };
        for pair in stations.windows(2) {
            let &(low, low_exact) = pair.first().ok_or_else(|| unsupported("missing rim station"))?;
            let &(high, high_exact) = pair.get(1).ok_or_else(|| unsupported("missing next rim station"))?;
            let (source_id, parameter) = coordinate_at(0.5 * low + 0.5 * high)?;
            let candidates: Vec<_> = native
                .iter()
                .filter(|&&(id, original)| {
                    original == source_id && record.edges.get(id).is_some_and(|edge| parameter > edge.interval[0] && parameter < edge.interval[1])
                })
                .collect();
            let [candidate] = candidates.as_slice() else { return Err(unsupported("rim segment does not have one intrinsic native interval")) };
            let (id, _) = **candidate;
            let edge = record.edges.get(id).ok_or_else(|| unsupported("missing native rim edge"))?;
            let parameter_on_edge = |t, exact: Option<(usize, f64)>| -> Result<f64> {
                let (original, parameter) = exact.map_or_else(|| coordinate_at(t), Ok)?;
                let value = original_parameter_on(&source_rec, original, parameter, source_id)?;
                let source_edge = source_rec.edges.get(source_id).ok_or_else(|| unsupported("missing exact source rim edge"))?;
                rim_parameter(source_edge, value, edge.interval).ok_or_else(|| unsupported(&format!(
                    "rim station escaped its known native interval: logical={logical:?}, arc=[{start:.17e},{span:.17e}], segment=[{low:.17e},{high:.17e}], t={t:.17e}, exact={exact:?}, original={original}, parameter={parameter:.17e}, source={source_id}, native={id}, value={value:.17e}, interval={:?}, source_interval={:?}, source_vertices={:?}",
                    edge.interval,source_edge.interval,source_edge.vertices
                )))
            };
            let (a, b) = (parameter_on_edge(low, low_exact)?, parameter_on_edge(high, high_exact)?);
            if a == b {
                continue;
            }
            let use_ = edge.uses.first().ok_or_else(|| unsupported("missing outer edge face"))?;
            let edge_id = u32::try_from(id).map_err(|_| unsupported("edge index overflow"))?;
            push(
                pieces,
                group,
                use_.face as usize,
                vec![DisplayGuidePoint::Edge { edge: edge_id, parameter: a }, DisplayGuidePoint::Edge { edge: edge_id, parameter: b }],
            )?;
        }
        Ok(())
    }
    fn project(&self, face: usize, point: Vec3, hint: Option<[f64; 2]>) -> Result<Node> {
        let geometry = self.surfaces.get(face).ok_or_else(|| unsupported("missing native chart"))?;
        let domain = self.domains.get(face).ok_or_else(|| unsupported("missing native chart domain"))?;
        let _ = domain;
        let parameters = scx_read::project(&geometry.surface, point, hint, f64::INFINITY).ok_or_else(|| unsupported("chart projection failed"))?;
        let point = scx_read::surface_point(&geometry.surface, parameters[0], parameters[1]);
        if !point.is_finite() {
            return Err(unsupported("chart projection was nonfinite"));
        }
        Ok(Node { face, uv: parameters, point, anchor: None })
    }
    fn rounding(&self, node: Node) -> Result<f64> {
        let geometry = self.surfaces.get(node.face).ok_or_else(|| unsupported("missing chart"))?;
        let domain = self.domains.get(node.face).ok_or_else(|| unsupported("missing domain"))?;
        let (_, du, dv) =
            scx_read::surface_derivs(&geometry.surface, node.uv[0], node.uv[1]).ok_or_else(|| unsupported("chart derivatives failed"))?;
        let scale = [0, 1].map(|d| domain.range[d].map_or(node.uv[d].abs(), |(a, b)| a.abs().max(b.abs()).max(b - a)));
        let rounding = 1024.0 * f64::EPSILON * (node.point.len() + du.len() * scale[0] + dv.len() * scale[1]);
        if !rounding.is_finite() || !du.is_finite() || !dv.is_finite() {
            return Err(unsupported("nonfinite chart identity bound"));
        }
        Ok(rounding)
    }
    fn identify(&self, point: Vec3) -> Result<Node> {
        let mut candidates = Vec::new();
        for face in 0..self.surfaces.len() {
            let node = self.project(face, point, None)?;
            let distance = node.point.dist(point);
            if distance <= self.rounding(node)? {
                candidates.push(node);
            }
        }
        let first = *candidates.first().ok_or_else(|| unsupported("guide station has no roundoff-qualified chart owner"))?;
        if candidates.len() > 1 {
            let DisplayGuidePoint::Edge { edge, parameter } = self.station(first)? else {
                return Err(unsupported("coincident charts do not have one topological boundary station"));
            };
            let record = &self.rec;
            let first_edge = record.edges.get(edge as usize).ok_or_else(|| unsupported("missing shared station edge"))?;
            let vertex = |edge: &RecEdge<'_>, t| edge.vertex_at(t);
            for &candidate in candidates.iter().skip(1) {
                let DisplayGuidePoint::Edge { edge: other, parameter: t } = self.station(candidate)? else {
                    return Err(unsupported("overlapping chart interiors do not establish an owner"));
                };
                let other_edge = record.edges.get(other as usize).ok_or_else(|| unsupported("missing coincident station edge"))?;
                let same_vertex = vertex(first_edge, parameter).is_some() && vertex(first_edge, parameter) == vertex(other_edge, t);
                let scale = parameter.abs().max(t.abs()).max(first_edge.interval[1] - first_edge.interval[0]);
                let same_edge = edge == other && (parameter - t).abs() <= 64.0 * f64::EPSILON * scale;
                if !same_vertex && !same_edge {
                    return Err(unsupported("coincident chart owners do not share the same native edge or vertex station"));
                }
            }
        }
        Ok(first)
    }
    fn station(&self, node: Node) -> Result<DisplayGuidePoint> {
        if let Some(anchor) = node.anchor {
            return Ok(anchor);
        }
        let face = self.rec.faces.get(node.face).ok_or_else(|| unsupported("missing face record"))?;
        let [edges] = face.loops.as_slice() else { return Err(unsupported("requires one chart loop")) };
        let mut boundary = Vec::new();
        for use_ in edges {
            let edge = self.rec.edges.get(use_.edge as usize).ok_or_else(|| unsupported("missing edge record"))?;
            let parameter = edge_parameter(use_.pcurve, edge.interval, node.uv)?;
            if parameter < edge.interval[0] || parameter > edge.interval[1] {
                continue;
            }
            let on = edge.curve.and_then(|c| scx_read::curve_point(c, parameter)).ok_or_else(|| unsupported("edge does not evaluate"))?;
            if on.dist(node.point) <= self.rounding(node)? {
                boundary.push((use_.edge, parameter));
            }
        }
        if let Some(&(edge, parameter)) = boundary.first() {
            // At a true corner several uses share the same native vertex. The
            // fixed prefix uses that vertex's exact point on every incident face.
            for &(other, t) in boundary.iter().skip(1) {
                let record = &self.rec;
                let a = record.edges.get(edge as usize).ok_or_else(|| unsupported("missing edge"))?;
                let b = record.edges.get(other as usize).ok_or_else(|| unsupported("missing edge"))?;
                let vertex = |edge: &RecEdge<'_>, t| edge.vertex_at(t);
                if vertex(a, parameter).is_none() || vertex(a, parameter) != vertex(b, t) {
                    return Err(unsupported("ambiguous boundary station"));
                }
            }
            return Ok(DisplayGuidePoint::Edge { edge, parameter });
        }
        Ok(DisplayGuidePoint::Surface(node.uv))
    }
    fn transition(&self, a: Node, b: Node) -> Result<(u32, f64)> {
        let record = &self.rec;
        let adjacent: Vec<_> = record
            .edges
            .iter()
            .enumerate()
            .filter(|(_, edge)| {
                edge.uses.iter().any(|use_| use_.face as usize == a.face) && edge.uses.iter().any(|use_| use_.face as usize == b.face)
            })
            .collect();
        let [(edge_id, edge)] = adjacent.as_slice() else { return Err(unsupported("chart transition does not have one exact shared edge")) };
        let use_for = |face: usize| -> Result<&scx_read::RecUse<'_>> {
            let face = record.faces.get(face).ok_or_else(|| unsupported("missing transition face"))?;
            let mut uses = face.loops.iter().flatten().filter(|use_| use_.edge as usize == *edge_id);
            let use_ = uses.next().ok_or_else(|| unsupported("missing transition pcurve"))?;
            if uses.next().is_some() {
                return Err(unsupported("ambiguous transition pcurve"));
            }
            Ok(use_)
        };
        let (left_use, right_use) = (use_for(a.face)?, use_for(b.face)?);
        let (left, right, _) = self.transition_feet(a, b)?;
        let (lp, rp) = (edge_parameter(left_use.pcurve, edge.interval, left.uv)?, edge_parameter(right_use.pcurve, edge.interval, right.uv)?);
        let parameter = (0.5 * lp + 0.5 * rp).clamp(edge.interval[0], edge.interval[1]);
        let point = edge.curve.and_then(|c| scx_read::curve_point(c, parameter)).ok_or_else(|| unsupported("transition curve failed"))?;
        let objective_rounding = 16.0 * f64::EPSILON.sqrt() * a.point.dist(b.point) + 4.0 * self.rounding(left)?.max(self.rounding(right)?);
        if left.point.dist(right.point) > objective_rounding
            || left.point.dist(point) > objective_rounding
            || right.point.dist(point) > objective_rounding
        {
            return Err(unsupported("projection transition does not approach its known shared edge continuously"));
        }
        for (face, use_) in [(a.face, left_use), (b.face, right_use)] {
            let parameters = use_.pcurve.and_then(|c| pcurve_eval(c, parameter)).ok_or_else(|| unsupported("transition pcurve failed"))?;
            let geometry = self.surfaces.get(face).ok_or_else(|| unsupported("missing transition chart"))?;
            let candidate =
                Node { face, uv: parameters, point: scx_read::surface_point(&geometry.surface, parameters[0], parameters[1]), anchor: None };
            if candidate.point.dist(point) > self.rounding(candidate)? {
                return Err(unsupported("exact transition pcurves disagree on the canonical edge station"));
            }
        }
        Ok((u32::try_from(*edge_id).map_err(|_| unsupported("edge index overflow"))?, parameter))
    }
}

/// A source corner can have two exact edge-coordinate descriptions. Transfer
/// only by the original shared vertex ID, never by a nearest world position.
fn original_parameter_on(record: &Rec<'_>, from: usize, parameter: f64, to: usize) -> Result<f64> {
    if from == to {
        return Ok(parameter);
    }
    let a = record.edges.get(from).ok_or_else(|| unsupported("missing original corner edge"))?;
    let b = record.edges.get(to).ok_or_else(|| unsupported("missing next original corner edge"))?;
    let vertex = if parameter == a.interval[0] {
        a.vertices[0]
    } else if parameter == a.interval[1] {
        a.vertices[1]
    } else {
        return Err(unsupported("source curve changed away from an exact corner"));
    };
    if vertex == b.vertices[0] {
        Ok(b.interval[0])
    } else if vertex == b.vertices[1] {
        Ok(b.interval[1])
    } else {
        Err(unsupported("source rim coordinates do not share a native vertex"))
    }
}

/// The two exact endpoints of one intrinsically closed source edge name the
/// same original vertex. A split native interval can require the other endpoint
/// description. No interior parameter, open edge, or nearby value is rewritten.
pub(in crate::forms) fn rim_parameter(source: &RecEdge<'_>, value: f64, interval: [f64; 2]) -> Option<f64> {
    if !value.is_finite() || !interval.iter().all(|value| value.is_finite()) || interval[0] >= interval[1] {
        return None;
    }
    if value >= interval[0] && value <= interval[1] {
        return Some(value);
    }
    if source.vertices[0] != source.vertices[1] {
        return None;
    }
    let alternative = if value == source.interval[0] {
        source.interval[1]
    } else if value == source.interval[1] {
        source.interval[0]
    } else {
        return None;
    };
    (alternative.is_finite() && (alternative == interval[0] || alternative == interval[1])).then_some(alternative)
}

/// A place on a rim arc, 0 to 1 along it, with the original edge and parameter it stands for where
/// that is known exactly.
type Station = (f64, Option<(usize, f64)>);

/// Puts the `stations` of an arc over `span` of its rim in order, each place once. The same corner
/// can come from the drawn rim and from the body's edge, and each is rounded on its own as a share
/// of the whole rim: two within a few roundings of that are one place, which keeps what is known
/// exactly. Left apart, they'd leave a segment with no room inside for a point of the edge.
fn merge_stations(stations: &mut Vec<Station>, span: f64) {
    let near = 8.0 * f64::EPSILON / span.abs();
    stations.sort_by(|a, b| a.0.total_cmp(&b.0));
    stations.dedup_by(|next, kept| {
        if next.0 - kept.0 > near {
            return false;
        }
        kept.1 = kept.1.or(next.1);
        // The arc's own end stays its end.
        if next.0 == 1.0 {
            kept.0 = 1.0;
        }
        true
    });
}

/// Coordinate on an already identified pcurve over the edge's `interval`: on a linear one the
/// projection onto it, which may lie past an end, on any other the nearest inside. This never
/// chooses an edge.
fn edge_parameter(curve: Option<&scx_curve::Curve2>, [low, high]: [f64; 2], point: [f64; 2]) -> Result<f64> {
    let curve = curve.ok_or_else(|| unsupported("requires chart pcurves"))?;
    let linear = match curve {
        scx_curve::Curve2::Line(_) => true,
        scx_curve::Curve2::Nurbs(n) => n.degree() == 1 && n.points().len() == 2,
        _ => false,
    };
    if !low.is_finite() || !high.is_finite() || low >= high {
        return Err(unsupported("invalid pcurve interval"));
    }
    if !linear {
        return nearest_parameter(curve, [low, high], point);
    }
    let (a, b) = (curve.point(low), curve.point(high));
    let [dx, dy] = [b.x - a.x, b.y - a.y];
    let length = dx * dx + dy * dy;
    if !length.is_finite() || length <= 0.0 {
        return Err(unsupported("degenerate pcurve"));
    }
    let fraction = ((point[0] - a.x) * dx + (point[1] - a.y) * dy) / length;
    Ok(if fraction == 0.0 {
        low
    } else if fraction == 1.0 {
        high
    } else {
        low + fraction * (high - low)
    })
}

/// The parameter in `[low, high]` where `curve` comes nearest to `point`: the best of evenly
/// spaced ones, then Newton's steps on the slope of the squared distance.
fn nearest_parameter(curve: &scx_curve::Curve2, [low, high]: [f64; 2], point: [f64; 2]) -> Result<f64> {
    const SPANS: u32 = 64;
    const STEPS: u32 = 16;
    let away = |t: f64| {
        let p = curve.point(t);
        let [dx, dy] = [p.x - point[0], p.y - point[1]];
        dx * dx + dy * dy
    };
    let at = |i: u32| if i == SPANS { high } else { low + (high - low) * f64::from(i) / f64::from(SPANS) };
    let seed = (0..=SPANS).map(at).min_by(|a, b| away(*a).total_cmp(&away(*b))).ok_or_else(|| unsupported("invalid pcurve interval"))?;
    if !away(seed).is_finite() {
        return Err(unsupported("pcurve does not evaluate"));
    }
    let mut best = seed;
    for _ in 0..STEPS {
        let jet = curve.jet::<2>(best, scx_nurbs::Approach::Above);
        let [d1, d2] = jet.d;
        let [dx, dy] = [jet.point.x - point[0], jet.point.y - point[1]];
        let (slope, bend) = (dx * d1.x + dy * d1.y, d1.x * d1.x + d1.y * d1.y + dx * d2.x + dy * d2.y);
        let next = (best - slope / bend).clamp(low, high);
        if !next.is_finite() || next == best {
            break;
        }
        best = next;
    }
    // At the foot itself the distance is flat and only rounding is left in it.
    Ok(if away(best) <= away(seed) * (1.0 + 1e-9) { best } else { seed })
}

#[cfg(test)]
mod tests {
    use super::merge_stations;

    /// The corner three quarters along an eighth of a rim, once from the drawn rim and once from the
    /// body's edge: 1.8e-15 apart, which is one rounding of a share of the whole rim (2.2e-16) over
    /// the arc's eighth. It is one place, and the edge's own parameter stays with it. The arc's ends
    /// stay 0 and 1, and places a millionth of a millionth apart stay two.
    #[test]
    fn a_corner_rounded_two_ways_is_one_station() {
        let corner = Some((2, 0.0));
        for span in [0.125, -0.125] {
            let mut stations = vec![(1.0, None), (0.75, None), (0.0, None), (0.749_999_999_999_998_2, corner), (0.5, None), (0.5 + 1e-12, None)];
            merge_stations(&mut stations, span);
            assert_eq!(stations, [(0.0, None), (0.5, None), (0.5 + 1e-12, None), (0.749_999_999_999_998_2, corner), (1.0, None)]);
            let mut ends = vec![(0.0, None), (1.0, None), (1e-15, Some((0, 0.0))), (1.0 - 1e-15, corner)];
            merge_stations(&mut ends, span);
            assert_eq!(ends, [(0.0, Some((0, 0.0))), (1.0, corner)]);
        }
    }
}
