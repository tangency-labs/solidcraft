//! Display paths embedded in certified rectangular native surface charts.
use super::*;
use solidcore::eval::{CurveEval, plan::uv as eval_uv};
use solidcore::math::det;

pub use cad_mesh::{DisplayGuide, DisplayGuidePoint, GuidedMesh};

const MAX_FACES: usize = 64;
const MAX_STATIONS: usize = 20_000;
const MAX_PLAN_NODES: usize = 200_000;

fn fail(why: &str) -> TessError {
    unsupported(format!("guided rectangular charts: {why}"))
}

/// Bit key for exact IEEE-754 `==` on a UV pair: `-0.0` matches `+0.0`. Callers skip NaN.
fn uv_key([u, v]: [f64; 2]) -> [u64; 2] {
    [
        if u == 0.0 { 0 } else { u.to_bits() },
        if v == 0.0 { 0 } else { v.to_bits() },
    ]
}

/// Guide indices grouped by `DisplayGuide::face`, in input order.
fn guides_by_face(guides: &[DisplayGuide], faces: usize) -> Vec<Vec<usize>> {
    let mut by_face = vec![Vec::new(); faces];
    for (id, guide) in guides.iter().enumerate() {
        if let Some(ids) = by_face.get_mut(guide.face as usize) {
            ids.push(id);
        }
    }
    by_face
}

/// First-match index of each finite UV in the fixed-node prefix, matching
/// `uv.iter().take(fixed).position(|point| *point == query)`.
fn first_fixed_uv(uv: &[[f64; 2]], fixed: usize) -> std::collections::BTreeMap<[u64; 2], usize> {
    let mut map = std::collections::BTreeMap::new();
    for (idx, point) in uv.iter().copied().take(fixed).enumerate() {
        if point.iter().all(|value| value.is_finite()) {
            map.entry(uv_key(point)).or_insert(idx);
        }
    }
    map
}

/// First index of `uv` in the map from [`first_fixed_uv`], or none for NaN.
fn first_fixed_index(
    map: &std::collections::BTreeMap<[u64; 2], usize>,
    uv: [f64; 2],
) -> Option<usize> {
    if uv.iter().all(|value| value.is_finite()) {
        map.get(&uv_key(uv)).copied()
    } else {
        None
    }
}

/// A full nonperiodic spline rectangle, certified from the actual oriented
/// linear pcurves, not from a trim's bounding box or sampled proximity.
fn rectangle(face: &brep::Face, surface: &EvalSurface) -> Result<[[f64; 2]; 2]> {
    let EvalSurface::Nurbs { .. } = surface else {
        return Err(fail("requires spline charts"));
    };
    let domain = eval_uv::domain(surface);
    let ([Some((u0, u1)), Some((v0, v1))], [None, None]) = (domain.range, domain.period) else {
        return Err(fail("requires bounded nonperiodic charts"));
    };
    if ![u0, u1, v0, v1].iter().all(|x| x.is_finite()) || u1 <= u0 || v1 <= v0 {
        return Err(fail("invalid chart interval"));
    }
    let [Loop::Edges { edges }] = face.loops.as_slice() else {
        return Err(fail("requires one rectangular loop"));
    };
    if edges.len() != 4 {
        return Err(fail("requires four exact parameter sides"));
    }
    let corners = [[u0, v0], [u1, v0], [u1, v1], [u0, v1]];
    let mut used = std::collections::BTreeSet::new();
    let mut previous = None;
    let mut first = None;
    for edge in edges {
        let brep::Curve2::Spline { knots, points } = &*edge.pcurve else {
            return Err(fail("requires linear pcurves"));
        };
        if points.len() != 2
            || knots.len() != 4
            || knots.first() != knots.get(1)
            || knots.get(2) != knots.get(3)
        {
            return Err(fail("requires linear bounded pcurves"));
        }
        let [low, high] = edge
            .pcurve
            .interval()
            .ok_or_else(|| fail("invalid pcurve interval"))?;
        let (a, b) = if edge.forward {
            (low, high)
        } else {
            (high, low)
        };
        let curve = kernel::curve2(&edge.pcurve);
        let a = curve.eval(a).ok_or_else(|| fail("invalid pcurve start"))?;
        let b = curve.eval(b).ok_or_else(|| fail("invalid pcurve end"))?;
        let ia = corners
            .iter()
            .position(|point| *point == a)
            .ok_or_else(|| fail("pcurve start is not a chart corner"))?;
        let ib = corners
            .iter()
            .position(|point| *point == b)
            .ok_or_else(|| fail("pcurve end is not a chart corner"))?;
        if (ia + 1) % 4 != ib && (ib + 1) % 4 != ia
            || previous.is_some_and(|point| point != a)
            || !used.insert([ia.min(ib), ia.max(ib)])
        {
            return Err(fail("pcurve rectangle does not close uniquely"));
        }
        first.get_or_insert(a);
        previous = Some(b);
    }
    if first != previous {
        return Err(fail("open pcurve rectangle"));
    }
    Ok([[u0, u1], [v0, v1]])
}

/// Tessellate certified spline charts and embed their display guide paths.
pub fn mesh_with_guides(
    b: &brep::Brep,
    t: &crate::MeshTolerance,
    size: f64,
    guides: &[DisplayGuide],
) -> Result<GuidedMesh> {
    let (tolerance, turn) = t.rules(size);
    if b.faces.is_empty() || b.faces.len() > MAX_FACES || guides.len() > MAX_STATIONS {
        return Err(fail("face/path budget exhausted"));
    }
    let count = guides
        .iter()
        .try_fold(0usize, |sum, guide| sum.checked_add(guide.points.len()))
        .ok_or_else(|| fail("station count overflow"))?;
    if count > MAX_STATIONS || guides.iter().any(|guide| guide.points.len() < 2) {
        return Err(fail("station budget exhausted or empty path"));
    }
    let mut stations = vec![Vec::new(); b.edges.len()];
    for guide in guides {
        let face = b
            .faces
            .get(guide.face as usize)
            .ok_or_else(|| fail("missing guide face"))?;
        for point in &guide.points {
            if let DisplayGuidePoint::Edge { edge, parameter } = point {
                if !parameter.is_finite() || !face_edges(face).any(|use_| use_.edge == *edge) {
                    return Err(fail("edge station does not belong to its face"));
                }
                stations
                    .get_mut(*edge as usize)
                    .ok_or_else(|| fail("missing guide edge"))?
                    .push(*parameter);
            }
        }
    }
    let (mut plan, stats) = plan_with_stations(b, tolerance, turn, None, Purpose::Display, &stations)?;
    if !stats.lenient.is_empty()
        || !stats.unmeshed.is_empty()
        || plan.vertex_count() > MAX_PLAN_NODES
        || plan.faces.len() != b.faces.len()
    {
        return Err(fail("native plan is incomplete or exceeds the node budget"));
    }
    let mut output = vec![Vec::new(); guides.len()];
    let mut total = 0usize;
    let mut native_curves = std::collections::BTreeMap::new();
    let by_face = guides_by_face(guides, b.faces.len());
    for fp in &mut plan.faces {
        let fi = fp.face as usize;
        let face = b
            .faces
            .get(fi)
            .ok_or_else(|| fail("missing planned face"))?;
        let surface = fp
            .surface
            .and_then(|id| plan.surfaces.get(id as usize))
            .ok_or_else(|| fail("missing planned surface"))?;
        let spans = rectangle(face, surface)?;
        let norm = |point: [f64; 2]| {
            [
                (point[0] - spans[0][0]) / (spans[0][1] - spans[0][0]),
                (point[1] - spans[1][0]) / (spans[1][1] - spans[1][0]),
            ]
        };
        let denorm = |point: [f64; 2]| {
            [
                spans[0][0] + point[0] * (spans[0][1] - spans[0][0]),
                spans[1][0] + point[1] * (spans[1][1] - spans[1][0]),
            ]
        };
        let indices = by_face
            .get(fi)
            .ok_or_else(|| fail("missing planned face"))?;
        let mut paths = Vec::with_capacity(indices.len());
        let mut first_fixed = None;
        for &id in indices {
            let guide = guides.get(id).ok_or_else(|| fail("missing guide"))?;
            let mut path = Vec::with_capacity(guide.points.len());
            for point in &guide.points {
                let uv = match *point {
                    DisplayGuidePoint::Surface(uv) => {
                        let normal = norm(uv);
                        if normal
                            .iter()
                            .any(|value| !value.is_finite() || *value <= 0.0 || *value >= 1.0)
                        {
                            return Err(fail(
                                "chart-boundary station needs an exact edge identity",
                            ));
                        }
                        uv
                    }
                    DisplayGuidePoint::Edge { edge, parameter } => {
                        let mut uses = face_edges(face).filter(|use_| use_.edge == edge);
                        let use_ = uses.next().ok_or_else(|| fail("missing pcurve"))?;
                        if uses.next().is_some() {
                            return Err(fail("ambiguous edge use"));
                        }
                        // Certified NURBS rectangles retain their record parameters.
                        // Use the boundary planner's pcurve evaluator and interval clamp.
                        let [low, high] = use_
                            .pcurve
                            .interval()
                            .ok_or_else(|| fail("invalid pcurve interval"))?;
                        let uv = kernel::curve2(&use_.pcurve)
                            .eval(parameter.clamp(low, high))
                            .ok_or_else(|| fail("pcurve station does not evaluate"))?;
                        // This exact parameter was merged before native planning,
                        // so it must already be a canonical fixed prefix node.
                        let map = first_fixed
                            .get_or_insert_with(|| first_fixed_uv(&fp.uv, fp.fixed.len()));
                        let node = first_fixed_index(map, uv)
                            .ok_or_else(|| fail("guided station lost its shared fixed node"))?;
                        let native = b
                            .edges
                            .get(edge as usize)
                            .ok_or_else(|| fail("missing canonical edge"))?;
                        let vertex = if parameter == native.interval[0] {
                            Some(native.vertices[0])
                        } else if parameter == native.interval[1] {
                            Some(native.vertices[1])
                        } else {
                            None
                        };
                        let expected = match vertex {
                            Some(vertex) => {
                                let vertex = b
                                    .vertices
                                    .get(vertex as usize)
                                    .ok_or_else(|| fail("missing canonical vertex"))?;
                                Vec3::new(vertex.point[0], vertex.point[1], vertex.point[2])
                            }
                            None => {
                                let curve = match native_curves.entry(edge) {
                                    std::collections::btree_map::Entry::Occupied(entry) => {
                                        entry.into_mut()
                                    }
                                    std::collections::btree_map::Entry::Vacant(entry) => {
                                        let curve = kernel::curve(native.parameters())
                                            .map_err(|_| fail("invalid canonical curve"))?;
                                        entry.insert(
                                            CurveEval::new(&curve)
                                                .map_err(|_| fail("invalid canonical curve"))?,
                                        )
                                    }
                                };
                                curve
                                    .point(parameter)
                                    .ok_or_else(|| fail("canonical curve does not evaluate"))?
                            }
                        };
                        if fp.fixed.get(node).copied() != Some(kernel::record_vec3(expected)) {
                            return Err(fail(
                                "guided station does not retain its canonical native edge or vertex position",
                            ));
                        }
                        uv
                    }
                };
                path.push(norm(uv));
            }
            paths.push(path);
        }
        let normalized: Vec<_> = fp.uv.iter().copied().map(norm).collect();
        let coverage = fp
            .triangles
            .iter()
            .try_fold(0.0, |sum, triangle| {
                let (a, b, c) = (
                    *normalized.get(triangle[0] as usize)?,
                    *normalized.get(triangle[1] as usize)?,
                    *normalized.get(triangle[2] as usize)?,
                );
                Some(sum + ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])).abs())
            })
            .ok_or_else(|| fail("invalid native triangle index"))?;
        if (coverage - 2.0).abs() > 2048.0 * f64::EPSILON * fp.triangles.len() as f64 {
            return Err(fail(
                "native plan does not cover its full certified rectangle",
            ));
        }
        // Exact duplicate UVs may share a CDT handle only if their canonical
        // fixed world values agree. A fixed/interior disagreement also refuses.
        let mut same = std::collections::BTreeMap::new();
        for (id, uv) in normalized.iter().enumerate() {
            let key = uv_key(*uv);
            let native_uv = *fp
                .uv
                .get(id)
                .ok_or_else(|| fail("invalid native parameter index"))?;
            let world =
                fp.fixed.get(id).copied().unwrap_or_else(|| {
                    surface.eval(native_uv[0], native_uv[1]).0
                });
            if same
                .insert(key, (native_uv, world))
                .is_some_and(|(previous_uv, previous_world)| {
                    previous_uv != native_uv || previous_world != world
                })
            {
                return Err(fail(
                    "duplicate parameters disagree on their canonical world point",
                ));
            }
        }
        let constrained = cdt::constrain_existing(&normalized, &fp.triangles, &paths)
            .ok_or_else(|| fail("bounded constraint arrangement was refused"))?;
        total = total
            .checked_add(constrained.points.len())
            .ok_or_else(|| fail("display node count overflow"))?;
        if total > MAX_PLAN_NODES {
            return Err(fail("display node budget exhausted"));
        }
        // Retain original UV bits; only new interior nodes are denormalized.
        let original = fp.uv.len();
        if constrained
            .points
            .iter()
            .skip(original)
            .any(|point| point.iter().any(|value| *value == 0.0 || *value == 1.0))
        {
            return Err(fail(
                "local constraints inserted an unshared chart-boundary node",
            ));
        }
        fp.uv.extend(
            constrained
                .points
                .iter()
                .skip(original)
                .copied()
                .map(denorm),
        );
        fp.triangles = constrained.triangles;
        qualify(surface, fp, tolerance, turn)?;
        for (&id, path) in indices.iter().zip(constrained.paths) {
            let curve =
                path.into_iter()
                    .map(|node| {
                        let node = node as usize;
                        let uv = fp
                            .uv
                            .get(node)
                            .ok_or_else(|| fail("guide node outside its face"))?;
                        let world =
                            fp.fixed.get(node).copied().unwrap_or_else(|| {
                                surface.eval(uv[0], uv[1]).0
                            });
                        if ![world.x, world.y, world.z].iter().all(|v| v.is_finite()) {
                            return Err(fail("nonfinite guide node"));
                        }
                        Ok(world)
                    })
                    .collect::<Result<Vec<_>>>()?;
            *output
                .get_mut(id)
                .ok_or_else(|| fail("missing output guide"))? = curve;
        }
    }
    let (mesh, refused) = plan.evaluate();
    if !refused.is_empty() {
        return Err(fail("native plan evaluation refused guided faces"));
    }
    Ok(GuidedMesh {
        mesh,
        guides: output,
    })
}

/// Apply the ordinary mesher's final centroid/side normal-departure contract to
/// the new cells, plus the caller's facet-angle rule. Refuse this bounded route
/// if more refinement would be needed; never report an unchecked coarse result.
fn qualify(
    surface: &EvalSurface,
    face: &FacePlan,
    tolerance: f64,
    turn: Option<size::Turn>,
) -> Result<()> {
    for triangle in &face.triangles {
        let mut points = [Vec3::ZERO; 3];
        let mut parameters = [[0.0; 2]; 3];
        let mut normals = [Vec3::ZERO; 3];
        for ((&id, point), (uv, normal)) in triangle
            .iter()
            .zip(&mut points)
            .zip(parameters.iter_mut().zip(&mut normals))
        {
            let id = id as usize;
            *uv = *face
                .uv
                .get(id)
                .ok_or_else(|| fail("invalid constrained triangle index"))?;
            let (evaluated, n) = surface.eval(uv[0], uv[1]);
            let (evaluated, n): (Vec3, Vec3) = (evaluated.into(), n.into());
            *point = face.fixed.get(id).copied().map_or(evaluated, kernel::vec3);
            *normal = n;
            if !point.is_finite() || !n.is_finite() {
                return Err(fail("invalid constrained cell evaluation"));
            }
        }
        let mut worst = 0.0_f64;
        for weights in [
            [1.0 / 3.0; 3],
            [0.5, 0.5, 0.0],
            [0.0, 0.5, 0.5],
            [0.5, 0.0, 0.5],
        ] {
            let uv = [
                parameters
                    .iter()
                    .zip(weights)
                    .map(|([u, _], weight)| u * weight)
                    .sum::<f64>(),
                parameters
                    .iter()
                    .zip(weights)
                    .map(|([_, v], weight)| v * weight)
                    .sum::<f64>(),
            ];
            let chord = points
                .iter()
                .zip(weights)
                .fold(Vec3::ZERO, |sum, (&point, weight)| sum + point * weight);
            let (point, du, dv) = surface
                .derivs(uv[0], uv[1]).map(crate::vec::k3)
                .ok_or_else(|| fail("constrained cell derivatives failed"))?;
            let departure = du.cross(dv).normalized().map_or_else(
                || point.dist(chord),
                |normal| (point - chord).dot(normal).abs(),
            );
            if !point.is_finite() || !du.is_finite() || !dv.is_finite() || !departure.is_finite() {
                return Err(fail("nonfinite constrained cell interior sample"));
            }
            worst = worst.max(departure);
        }
        let [a, b, c] = normals;
        let angle = [(a, b), (b, c), (c, a)]
            .into_iter()
            .map(|(a, b)| det::acos(a.dot(b).clamp(-1.0, 1.0)))
            .fold(0.0, f64::max);
        if worst > tolerance || turn.is_some_and(|turn| turn.exceeds(angle, worst)) {
            return Err(fail("constrained cells require further display refinement"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn surface_guide(face: u32) -> DisplayGuide {
        DisplayGuide {
            face,
            points: vec![
                DisplayGuidePoint::Surface([0.25, 0.25]),
                DisplayGuidePoint::Surface([0.5, 0.5]),
            ],
        }
    }

    #[test]
    fn uv_key_treats_signed_zero_as_zero() {
        assert_eq!(uv_key([0.0, -0.0]), [0, 0]);
        assert_eq!(uv_key([-0.0, 1.0]), [0, 1.0_f64.to_bits()]);
        assert_eq!(uv_key([1.0, 2.0]), [1.0_f64.to_bits(), 2.0_f64.to_bits()]);
    }

    /// Indexed lookup keeps `.position(...)` first-match, signed-zero, and NaN
    /// semantics on the fixed prefix.
    #[test]
    fn first_fixed_uv_matches_linear_position() {
        let uv = [
            [1.0, 0.0],
            [0.0, 1.0],
            [1.0, 0.0],
            [-0.0, 0.0],
            [f64::NAN, 0.0],
            [2.0, 2.0],
        ];
        let linear = |query: [f64; 2]| uv.iter().take(5).position(|point| *point == query);
        let map = first_fixed_uv(&uv, 5);
        for query in [
            [1.0, 0.0],
            [0.0, 1.0],
            [0.0, 0.0],
            [-0.0, 0.0],
            [2.0, 2.0],
            [f64::NAN, 0.0],
            [3.0, 3.0],
        ] {
            assert_eq!(first_fixed_index(&map, query), linear(query), "{query:?}");
        }
        assert_eq!(first_fixed_index(&map, [1.0, 0.0]), Some(0));
        assert_eq!(first_fixed_index(&map, [2.0, 2.0]), None);
    }

    #[test]
    fn guides_by_face_keeps_input_order_per_face() {
        let guides = [surface_guide(1), surface_guide(0), surface_guide(1)];
        assert_eq!(guides_by_face(&guides, 2), vec![vec![1], vec![0, 2]]);
        assert_eq!(
            guides_by_face(&guides, 3),
            vec![vec![1], vec![0, 2], vec![]]
        );
    }
}
