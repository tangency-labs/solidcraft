//! A new exact-rim cap candidate, prepared without changing the editable Form.
use super::{Definition, FittedSource, Placement, convert_source, edge_curve};
use crate::kernel::history::{EdgeOrigin, FaceOrigin};
use crate::{DocError, Result, kernel};
use solidcraft_feature_forms::hierarchy::QuadCapRim;
use solidcraft_geom::CollectBTree as _;
use solidcraft_geom::SliceSort as _;
use solidcraft_geom::bspline::NurbsSurface;
use solidcraft_geom::bspline::{HPoint, SplineError, SplineResult};
use solidcraft_geom::fill_iso::QuadCapPiece;
use solidcraft_kernel::api::topology::TopoLoop;
use solidcraft_kernel::form_maths::{CapPiece, CapSupport, CapTensor};
use std::collections::{BTreeMap, BTreeSet};

const CORNERS: [[f64; 2]; 4] = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];

/// Qualified geometry and ownership for a candidate Form snapshot.
pub struct PreparedQuadCap {
    pub face: usize,
    pub rim: QuadCapRim,
    pub surface: NurbsSurface,
    pub body: kernel::Body,
    pub face_owners: Vec<usize>,
}

/// Construct a new definition with a replayable cap and validate the exact
/// sewn CAD body before returning it to the authoring caller.
pub fn author_quad_cap(definition: &Definition, tolerance: f64, edges: &[[usize; 2]], vertices: &[usize]) -> Result<Definition> {
    let (candidate, _) = cap_definition(definition, tolerance, edges, vertices)?;
    super::convert(&candidate, tolerance)?;
    Ok(candidate)
}

/// Preview the same cap definition and native qualification used by authoring.
/// The body uses the Form's placement while its cap tensor stays local.
pub fn prepare_quad_cap(definition: &Definition, tolerance: f64, edges: &[[usize; 2]], vertices: &[usize]) -> Result<PreparedQuadCap> {
    let (candidate, face) = cap_definition(definition, tolerance, edges, vertices)?;
    let (body, report, source) = convert_source(&candidate, tolerance)?;
    let cap = source.quad_caps.into_iter().find(|cap| cap.face == face).ok_or_else(|| invalid("missing fitted quad cap"))?;
    Ok(PreparedQuadCap { face: cap.face, rim: cap.rim, surface: cap.surface, body, face_owners: report.patch_roots })
}

fn cap_definition(definition: &Definition, tolerance: f64, edges: &[[usize; 2]], vertices: &[usize]) -> Result<(Definition, usize)> {
    if !(1e-6..=1.0).contains(&tolerance) {
        return Err(invalid("quad cap fit tolerance must be 0.000001..1 mm"));
    }
    if definition.matching.is_some() || definition.profile.is_some() || definition.symmetry.is_some() {
        return Err(invalid("quad cap preparation requires an independent Form without symmetry"));
    }
    let mut out = definition.clone();
    let hierarchy = out.hierarchy.as_mut().ok_or_else(|| invalid("quad cap preparation requires a refined Form"))?;
    let face = hierarchy.reserve_quad_cap(edges, vertices).map_err(invalid)?;
    Ok((out, face))
}

pub(super) struct FittedQuadCap {
    pub(super) face: usize,
    rim: QuadCapRim,
    pub(super) surface: NurbsSurface,
    operand: usize,
    edges: CapEdges,
}

enum CapEdges {
    Single([usize; 4]),
    Atlas { edge_sides: BTreeMap<usize, usize>, faces: usize },
}

impl FittedQuadCap {
    pub(super) fn append(definition: &Definition, source: &mut FittedSource, face: usize, rim: QuadCapRim) -> Result<()> {
        let edges = rim.sides.each_ref().map(|side| side.edge);
        let exact = edge_curve::fitted_edge_curves(definition, source, &edges)?;
        let mut remaining = 2_000_000;
        let curves = exact
            .iter()
            .zip(&edges)
            .map(|(curve, &[a, b])| -> Result<Vec<QuadCapPiece>> {
                let mut pieces = curve.with_placement(&Placement::default())?.rational_pieces_bounded(&mut remaining)?;
                pieces.sort_by_erased(|(a, _), (b, _)| a[0].total_cmp(&b[0]));
                if a > b {
                    pieces.reverse();
                    for (range, curve) in &mut pieces {
                        *range = [1.0 - range[1], 1.0 - range[0]];
                        curve.knots.reverse();
                        for knot in &mut curve.knots {
                            *knot = 1.0 - *knot;
                        }
                        curve.ctrl.reverse();
                    }
                }
                Ok(pieces)
            })
            .collect::<Result<Vec<_>>>()?;
        let curves: [Vec<QuadCapPiece>; 4] = curves.try_into().map_err(|_| invalid("missing exact quad cap side"))?;
        let support = quad_cap_support(curves.each_ref().map(Vec::as_slice)).map_err(invalid)?;
        let boundaries = [CORNERS.to_vec()];
        let (surface, sheet) = match support {
            CapSupport::Tensor(surface) => {
                // Zero allows the exact pole atlas and excludes a sampled chart fit.
                let (sheet, deviation) = kernel::fitted_nurbs_region_sheet(&surface, &boundaries, 0.0)?;
                if deviation != 0.0 {
                    return Err(invalid("quad cap chart must preserve the exact cap surface"));
                }
                (surface, sheet)
            }
            CapSupport::PlanarRim(surface) => {
                let sheet = kernel::nurbs_region_sheet_with_planar_support(&surface, &boundaries)?;
                if sheet.topology().face_count() != 1
                    || !matches!(sheet.face_exact(0).map(|face| face.surface), Some(solidcraft_kernel::api::record::brep::Surface::Plane { .. }))
                {
                    return Err(invalid("quad cap needs a plane bounded by its four source edges"));
                }
                (surface, sheet)
            }
        };
        let edges = if sheet.face_count() == 1 {
            CapEdges::Single(cap_edge_sides(&sheet, &surface)?)
        } else {
            CapEdges::Atlas { edge_sides: atlas_edge_sides(&sheet, &surface)?, faces: sheet.face_count() }
        };
        let operand = source.sheets.len();
        if source.fit.patch_roots.contains(&face) {
            return Err(invalid("quad cap face slot collides with the retained skin"));
        }
        source.sheets.push(sheet);
        source.quad_caps.push(Self { face, rim, surface, operand, edges });
        Ok(())
    }
}

pub(super) fn qualify(caps: &[FittedQuadCap], body: &kernel::Body, face_owners: &[usize], source_owners: &[usize], closed: bool) -> Result<()> {
    if face_owners.iter().copied().collect_btree_set() != source_owners.iter().copied().collect() {
        return Err(invalid("quad cap sewing lost a logical face owner"));
    }
    if body.is_surface() == closed {
        return Err(invalid("quad caps did not retain the expected open or closed topology"));
    }
    for cap in caps {
        if cap.rim.closes_skin != closed {
            return Err(invalid("quad cap opening count disagrees with the logical surface"));
        }
        match &cap.edges {
            CapEdges::Single(edge_sides) => check_cap_seams(body, face_owners, source_owners, cap, edge_sides)?,
            CapEdges::Atlas { edge_sides, faces } => check_atlas_seams(body, face_owners, source_owners, cap, edge_sides, *faces)?,
        }
    }
    let validity = kernel::validity(body);
    if !validity.ok() {
        return Err(invalid(format!("quad caps failed native validity: {validity:?}")));
    }
    Ok(())
}

// The original unit corners are exact anchors on the native rim.
fn cap_corners(surface: &NurbsSurface) -> Result<[[f64; 3]; 4]> {
    let mut corners = [[0.0; 3]; 4];
    for (index, [u, v]) in CORNERS.into_iter().enumerate() {
        let p = surface.eval(u, v).map_err(invalid)?;
        let point = [p.x, p.y, p.z];
        if !p.is_finite() || corners[..index].contains(&point) {
            return Err(invalid("quad cap needs four distinct finite corners"));
        }
        corners[index] = point;
    }
    Ok(corners)
}

// Planar support changes only the support and pcurves.
fn cap_edge_sides(sheet: &kernel::Body, surface: &NurbsSurface) -> Result<[usize; 4]> {
    let corners = cap_corners(surface)?;
    let topology = sheet.topology();
    if topology.face_count() != 1 {
        return Err(invalid("quad cap needs one source face"));
    }
    let loops = topology.face_loops(0).unwrap_or_default();
    let [TopoLoop::Edges(edges)] = loops.as_slice() else { return Err(invalid("quad cap needs one source wire")) };
    let mut sides = [None; 4];
    for &(edge, forward) in edges {
        let ends = topology.edge_vertices(edge as usize).ok_or_else(|| invalid("quad cap lost a source edge"))?;
        let [a, b] = if forward { ends } else { [ends[1], ends[0]] };
        let a: [f64; 3] = sheet.vertex_point(a as usize).ok_or_else(|| invalid("quad cap lost an edge start"))?.into();
        let b: [f64; 3] = sheet.vertex_point(b as usize).ok_or_else(|| invalid("quad cap lost an edge end"))?.into();
        let side = (0..4)
            .find(|&side| a == corners[side] && b == corners[(side + 1) % 4])
            .ok_or_else(|| invalid("quad cap edge is not a directed source chart side"))?;
        let slot = sides.get_mut(edge as usize).ok_or_else(|| invalid("quad cap lost its source edge slots"))?;
        if slot.replace(side).is_some() {
            return Err(invalid("quad cap repeated a source edge"));
        }
    }
    let [Some(a), Some(b), Some(c), Some(d)] = sides else { return Err(invalid("quad cap is missing a source chart side")) };
    if solidcraft_geom::btree_set_from([a, b, c, d]).len() != 4 {
        return Err(invalid("quad cap lost distinct source chart sides"));
    }
    Ok([a, b, c, d])
}

fn check_cap_seams(body: &kernel::Body, owners: &[usize], source_owners: &[usize], cap: &FittedQuadCap, edge_sides: &[usize; 4]) -> Result<()> {
    let mut caps = owners.iter().enumerate().filter_map(|(index, &owner)| (owner == cap.face).then_some(index));
    let face = caps.next().filter(|_| caps.next().is_none()).ok_or_else(|| invalid("quad cap sewing did not retain one distinct face"))?;
    let history = body.history().ok_or_else(|| invalid("quad cap sewing has no exact edge history"))?;
    let loops = kernel::face_boundaries(body, face)?;
    let [boundary] = loops.as_slice() else { return Err(invalid("quad cap sewing did not retain one rim")) };
    let mut seen = BTreeSet::new();
    for edge in boundary {
        let provenance = history.edges.get(edge.edge).ok_or_else(|| invalid("missing sewn quad cap edge history"))?;
        let mut sides = provenance.origins.iter().filter_map(|origin| match *origin {
            EdgeOrigin::Edge { operand: source, edge } if source == cap.operand => edge_sides.get(edge).copied(),
            _ => None,
        });
        let side = sides.next().filter(|_| sides.next().is_none()).ok_or_else(|| invalid("sewn cap edge lost its source side"))?;
        let owner = edge.neighbor.and_then(|neighbor| owners.get(neighbor));
        let expected = cap.rim.sides[side].owner;
        let mut retained = provenance.origins.iter().filter_map(|origin| match *origin {
            EdgeOrigin::Edge { operand: source, .. } if source != cap.operand => source_owners.get(source).copied(),
            _ => None,
        });
        if owner != Some(&expected) || retained.next() != Some(expected) || retained.any(|owner| owner != expected) {
            return Err(invalid("quad cap sewn edge has the wrong retained owner"));
        }
        seen.insert(side);
    }
    if seen.len() != 4 {
        return Err(invalid("quad cap sewing lost a rim side"));
    }
    Ok(())
}

// Exact atlas cells partition the unit chart. Walk the exterior ring between
// the four original corners to assign each restricted edge to its source side.
fn atlas_edge_sides(sheet: &kernel::Body, surface: &NurbsSurface) -> Result<BTreeMap<usize, usize>> {
    let corners = cap_corners(surface)?;
    let topology = sheet.topology();
    let mut incident = BTreeMap::<u32, Vec<(usize, u32)>>::new();
    let mut count = 0;
    for index in (0..topology.edge_count()).filter(|&edge| topology.edge_uses(edge).is_some_and(|uses| uses.len() == 1)) {
        let Some([a, b]) = topology.edge_vertices(index) else { continue };
        if a == b {
            return Err(invalid("quad cap atlas perimeter has a closed edge"));
        }
        incident.entry(a).or_default().push((index, b));
        incident.entry(b).or_default().push((index, a));
        count += 1;
    }
    let mut anchors = [None; 4];
    for (&vertex, edges) in &incident {
        if edges.len() != 2 {
            return Err(invalid("quad cap atlas perimeter branches or is open"));
        }
        let point: [f64; 3] = sheet.vertex_point(vertex as usize).ok_or_else(|| invalid("missing quad cap atlas perimeter vertex"))?.into();
        if let Some(index) = corners.iter().position(|&corner| corner == point)
            && anchors[index].replace(vertex).is_some()
        {
            return Err(invalid("quad cap atlas has an ambiguous corner"));
        }
    }
    let [Some(a), Some(b), Some(c), Some(d)] = anchors else { return Err(invalid("quad cap atlas lost an exact corner")) };
    let anchors = [a, b, c, d];
    let mut at = a;
    let mut previous_edge = None;
    let mut previous_corner = 0;
    let mut run = Vec::new();
    let mut completed = BTreeSet::new();
    let mut sides = BTreeMap::new();
    for step in 0..count {
        let (edge, next) = incident
            .get(&at)
            .and_then(|edges| edges.iter().copied().find(|&(edge, _)| Some(edge) != previous_edge))
            .ok_or_else(|| invalid("quad cap atlas perimeter has no successor"))?;
        previous_edge = Some(edge);
        run.push(edge);
        at = next;
        if at == a && step + 1 != count {
            return Err(invalid("quad cap atlas has multiple perimeter rings"));
        }
        let Some(corner) = anchors.iter().position(|&vertex| vertex == at) else { continue };
        let side = if (previous_corner + 1) % 4 == corner {
            previous_corner
        } else if (corner + 1) % 4 == previous_corner {
            corner
        } else {
            return Err(invalid("quad cap atlas perimeter changed corner order"));
        };
        if !completed.insert(side) {
            return Err(invalid("quad cap atlas repeated a perimeter side"));
        }
        for edge in run.drain(..) {
            if sides.insert(edge, side).is_some() {
                return Err(invalid("quad cap atlas repeated a perimeter edge"));
            }
        }
        previous_corner = corner;
    }
    if at != a || completed.len() != 4 || sides.len() != count {
        return Err(invalid("quad cap atlas lost a perimeter side"));
    }
    Ok(sides)
}

// Check that every source atlas face and exterior edge survives sewing.
// The same edge may contribute to several sewn edges after a trim split.
fn check_atlas_seams(
    body: &kernel::Body,
    owners: &[usize],
    source_owners: &[usize],
    cap: &FittedQuadCap,
    edge_sides: &BTreeMap<usize, usize>,
    face_count: usize,
) -> Result<()> {
    let history = body.history().ok_or_else(|| invalid("quad cap atlas sewing has no exact history"))?;
    let mut atlas_faces = BTreeSet::new();
    let mut rim_edges = BTreeSet::new();
    for (face, &owner) in owners.iter().enumerate().filter(|(_, owner)| **owner == cap.face) {
        let origins = history.faces.get(face).ok_or_else(|| invalid("missing sewn quad cap atlas face history"))?;
        let [FaceOrigin::Face { operand, face: source }] = origins.origins.as_slice() else {
            return Err(invalid("sewn quad cap atlas face has no unique source"));
        };
        if *operand != cap.operand || *source >= face_count || !atlas_faces.insert(*source) {
            return Err(invalid("quad cap atlas lost a distinct source face"));
        }
        let loops = kernel::face_boundaries(body, face)?;
        let [boundary] = loops.as_slice() else { return Err(invalid("quad cap atlas chart has no unique boundary")) };
        for edge in boundary {
            let provenance = history.edges.get(edge.edge).ok_or_else(|| invalid("missing sewn quad cap atlas edge history"))?;
            let mut source = None;
            let mut retained = None;
            for origin in &provenance.origins {
                let EdgeOrigin::Edge { operand, edge } = *origin else {
                    return Err(invalid("quad cap atlas sewing generated an unsupported edge"));
                };
                if operand == cap.operand {
                    if source.replace(edge).is_some() {
                        return Err(invalid("quad cap atlas edge has multiple source edges"));
                    }
                } else {
                    let owner = *source_owners.get(operand).ok_or_else(|| invalid("missing quad cap atlas seam owner"))?;
                    if retained.replace(owner).is_some_and(|old| old != owner) {
                        return Err(invalid("quad cap atlas seam has conflicting retained owners"));
                    }
                }
            }
            let source = source.ok_or_else(|| invalid("quad cap atlas edge has no source"))?;
            let neighbor = edge.neighbor.and_then(|neighbor| owners.get(neighbor)).copied();
            if let Some(&side) = edge_sides.get(&source) {
                let expected = Some(cap.rim.sides[side].owner);
                if retained != expected || neighbor != expected {
                    return Err(invalid("quad cap atlas rim did not sew to its retained side owner"));
                }
                rim_edges.insert(source);
            } else if neighbor != Some(owner) || retained.is_some() {
                return Err(invalid("quad cap atlas has an unsewn internal edge"));
            }
        }
    }
    if atlas_faces.len() != face_count || rim_edges.iter().ne(edge_sides.keys()) {
        return Err(invalid("quad cap atlas did not retain every face and rim side"));
    }
    Ok(())
}

/// The certified support of a G0 tensor cap over four ordered exact rim sides, its tensor as a
/// NURBS surface. The router's [`solidcraft_kernel::form_maths::quad_cap_support`] normalises,
/// embeds, blends and certifies the sides; the pieces are only lent to it, never changed.
fn quad_cap_support(sides: [&[QuadCapPiece]; 4]) -> SplineResult<CapSupport<NurbsSurface>> {
    let views = sides.map(|side| {
        side.iter()
            .map(|(range, curve)| CapPiece { range: *range, degree: curve.degree, knots: &curve.knots, controls: &curve.ctrl })
            .collect::<Vec<_>>()
    });
    let support =
        solidcraft_kernel::form_maths::quad_cap_support(views.each_ref().map(Vec::as_slice)).map_err(|error| SplineError::Invalid(error.0))?;
    let surface = |tensor: CapTensor| {
        let controls = tensor.controls.into_iter().map(|[x, y, z, w]| HPoint { x, y, z, w }).collect();
        NurbsSurface::from_homogeneous(tensor.degree, tensor.knots, controls)
    };
    match support {
        CapSupport::Tensor(tensor) => Ok(CapSupport::Tensor(surface(tensor)?)),
        CapSupport::PlanarRim(tensor) => Ok(CapSupport::PlanarRim(surface(tensor)?)),
    }
}

fn invalid(error: impl std::fmt::Display) -> DocError {
    DocError::Invalid(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::det::DetMath;
    use cad_values::Vec3;
    use solidcraft_geom::bspline::segment;
    use solidcraft_geom::prelude::*;

    /// A single tensor cap ([`quad_cap_support`]), refused where only a planar rim is certified
    /// (moved from geom's fill tests with the cap's glue).
    fn quad_cap(sides: [&[QuadCapPiece]; 4]) -> SplineResult<NurbsSurface> {
        match quad_cap_support(sides)? {
            CapSupport::Tensor(surface) => Ok(surface),
            CapSupport::PlanarRim(_) => Err(SplineError::Invalid("quad cap has no conservative regularity certificate".into())),
        }
    }

    #[test]
    fn exact_quad_cap_reproduces_a_rational_quarter_cylinder_with_split_directed_sides() {
        use solidcraft_geom::bspline::CurveN;
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let arc = [HPoint::weighted(Vec3::X, 1.0), HPoint::weighted(Vec3::new(1.0, 1.0, 0.0), w), HPoint::weighted(Vec3::Y, 1.0)];
        let knots = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let cut = 0.375;
        let curve = |[a, b]: [f64; 2], z: f64, reverse: bool| {
            let (k, h) = segment(2, &knots, &arc, a, b).unwrap();
            let values = |p: HPoint| [p.x, p.y, p.z + p.w * z, p.w];
            let spline = if reverse {
                CurveN { degree: 2, knots: k.iter().rev().map(|&t| (b - t) / (b - a)).collect(), ctrl: h.into_iter().rev().map(values).collect() }
            } else {
                CurveN { degree: 2, knots: k.iter().map(|&t| (t - a) / (b - a)).collect(), ctrl: h.into_iter().map(values).collect() }
            };
            (if reverse { [1.0 - b, 1.0 - a] } else { [a, b] }, spline)
        };
        let line = |a: Vec3, b: Vec3| {
            ([0.0, 1.0], CurveN { degree: 1, knots: vec![0.0, 0.0, 1.0, 1.0], ctrl: vec![[a.x, a.y, a.z, 1.0], [b.x, b.y, b.z, 1.0]] })
        };
        let mut bottom = [curve([0.0, cut], 0.0, false), curve([cut, 1.0], 0.0, false)];
        let right = [line(Vec3::Y, Vec3::Y + Vec3::Z * 2.0)];
        let top = [curve([cut, 1.0], 2.0, true), curve([0.0, cut], 2.0, true)];
        let left = [line(Vec3::X + Vec3::Z * 2.0, Vec3::X)];
        let cap = quad_cap([&bottom, &right, &top, &left]).unwrap();
        for i in 0..=100 {
            let u = i as f64 / 100.0;
            let h = arc[0] * (1.0 - u).det_powi(2) + arc[1] * (2.0 * u * (1.0 - u)) + arc[2] * u.det_powi(2);
            let point = h.project().unwrap();
            for v in [0.0, 0.2, 0.5, 0.8, 1.0] {
                assert!(cap.eval(u, v).unwrap().dist(point + Vec3::Z * (2.0 * v)) < 1e-11, "u={u}, v={v}");
            }
        }
        assert!(quad_cap([&bottom, &left, &top, &right]).is_err(), "crossed rim order is invalid");
        bottom[1].0[0] += 1e-5;
        assert!(quad_cap([&bottom, &right, &top, &left]).is_err(), "a missing rim interval must not be interpolated");
        bottom[1].0[0] = cut;
        bottom[1].1.ctrl[1][3] = f64::INFINITY;
        assert!(quad_cap([&bottom, &right, &top, &left]).is_err(), "hostile homogeneous data is refused");
    }

    // Names solidcore's own piece limit (`services`), which the stub kernel has no twin of.
    #[cfg(feature = "solidcore")]
    #[test]
    fn quad_cap_adapter_keeps_source_pieces_intact_on_success_and_refusal() {
        use solidcraft_geom::bspline::CurveN;
        let corners = [[0., 0.], [1., 0.], [1., 1.], [0., 1.]];
        let sides = std::array::from_fn::<_, 4, _>(|i| {
            let [a, b] = [corners[i], corners[(i + 1) % 4]];
            vec![([0., 1.], CurveN { degree: 1, knots: vec![0., 0., 1., 1.], ctrl: vec![[a[0], a[1], 0., 1.], [b[0], b[1], 0., 1.]] })]
        });
        let saved = sides.clone();
        let surface = quad_cap(sides.each_ref().map(Vec::as_slice)).unwrap();
        assert!(surface.eval(0.3, 0.7).unwrap().dist(Vec3::new(0.3, 0.7, 0.)) < 1e-13);
        assert_eq!(sides, saved);
        let mut gap = sides.clone();
        gap[0][0].0[0] = 0.125;
        let saved = gap.clone();
        assert!(quad_cap(gap.each_ref().map(Vec::as_slice)).is_err());
        assert_eq!(gap, saved);
        let mut negative = sides.clone();
        negative[2][0].1.ctrl[0][3] = -1.;
        let saved = negative.clone();
        assert!(quad_cap(negative.each_ref().map(Vec::as_slice)).is_err());
        assert_eq!(negative, saved);
        let mut over = sides.clone();
        over[0] = vec![sides[0][0].clone(); kernel::services::form_fill::quad_cap::MAX_PIECES + 1];
        let saved = over.clone();
        assert!(quad_cap(over.each_ref().map(Vec::as_slice)).is_err());
        assert_eq!(over, saved);
    }
}
