//! Straight material-removing grooves on an existing cylindrical face. The
//! complete body's topology decides the construction before any cut is made.

use std::sync::Arc;

use cad_geom::cylinder::{
    axial_heights, axis_radial_deviation, disk_radial_bound, full_turn_error, projected_radial_bound, radial_distance, ring_axis_agrees,
    ring_height_amplitude, ring_plane_offset,
};
use cad_geom::plane_geom::PlaneGeom;
use cad_geom::v_grooves::{AxialRefusal, Profile, Refusal, axial_band};
use cad_geom::vec_geom::Vec2Geom;
use solidcore_record::{
    Plane, Region2, Vec2, Vec3,
    brep::{Loop, Surface},
};
use solidcraft_kernel_api::{KnurlRequest, KnurlResult};

use crate::history::{BodyHistory, Change, EdgeOrigin, EdgeProv, FaceOrigin, FaceProv, History, Side};
use crate::{Body, BoolOp, KernelError, Result};

mod direct;
mod single_skin;

pub const DIRECT_LIMIT: u32 = 500;
pub const CUT_LIMIT: u32 = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Algorithm {
    Direct,
    CompoundCut,
}

/// Distances in millimetres. Offset starts at the first end of the cylinder's
/// oriented frame. `reverse` starts at its other end. The azimuth is taken
/// from the cylinder support, so reversing the axial direction keeps groove zero.
#[derive(Clone, Copy, Debug)]
pub struct Request {
    pub pitch: f64,
    pub depth: f64,
    pub angle_deg: f64,
    pub offset: f64,
    pub length: f64,
    pub reverse: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SideOfGroove {
    FirstFlank,
    SecondFlank,
    Start,
    End,
}

/// A construction role for downstream persistent naming. Including the pattern
/// count prevents a rebuild from silently retargeting an old groove ordinal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GrooveFace {
    pub count: u32,
    pub index: u32,
    pub side: SideOfGroove,
}

impl GrooveFace {
    fn segment(self) -> usize {
        let side = match self.side {
            SideOfGroove::FirstFlank => 0,
            SideOfGroove::SecondFlank => 1,
            SideOfGroove::Start => 2,
            SideOfGroove::End => 3,
        };
        // Reserve one slot per index at each smaller count, so changing a
        // route's resource limit cannot renumber existing references.
        let previous = self.count * self.count.saturating_sub(1) / 2;
        ((previous + self.index) * 4 + side) as usize
    }
}

pub struct Knurled {
    pub body: Body,
    pub algorithm: Algorithm,
    pub groove_count: u32,
    pub effective_pitch: f64,
    pub root_diameter: f64,
    /// Indexed by the result's canonical face order. Stock faces resolve via
    /// the body's checked history, over the single original operand.
    pub groove_faces: Vec<Option<GrooveFace>>,
}

#[derive(Clone)]
struct Rim {
    station: f64,
    edges: Vec<usize>,
}

struct Band {
    frame: Plane,
    radius: f64,
    height: f64,
    face: usize,
    rims: [Rim; 2],
    /// Every non-rim boundary edge is used on both sides by this face.
    seam_only: bool,
}

struct SimpleStock {
    caps: [usize; 2],
    bore: Option<Band>,
}

fn invalid(reason: impl Into<String>) -> KernelError {
    KernelError::Invalid(format!("Knurl: {}", reason.into()))
}

fn refused(r: Refusal) -> KernelError {
    match r {
        Refusal::InvalidSize => invalid("pitch, depth and angle must be finite and the groove must be wider than the body tolerance"),
        Refusal::Count { limit } => invalid(format!("pitch must give between 2 and {limit} grooves for this construction")),
        Refusal::Wall => invalid("groove depth reaches the cylinder axis"),
        Refusal::Land => invalid("the requested grooves or cutter envelopes meet or leave a land smaller than the body tolerance"),
    }
}

fn circle_on(frame: &Plane, radius: f64, tolerance: f64, circle: &crate::EdgeCircle) -> bool {
    let Some(rim) = Plane::from_normal(circle.center, circle.axis.vec()) else { return false };
    (circle.radius - radius).abs() <= tolerance
        && radial_distance(frame, circle.center) <= tolerance
        && ring_height_amplitude(frame, &rim, radius) <= tolerance
}

fn exact_circle(body: &Body, edge: usize) -> Option<crate::EdgeCircle> {
    let curve = body.edge_curve(edge)?;
    let crate::EdgeCurveKind::Circle { center, axis, radius, span } = curve.kind() else { return None };
    let [a, b] = curve.interval();
    Some(crate::EdgeCircle { center, axis, radius, start: curve.point(a)?, end: curve.point(b)?, angle: span })
}

/// A rim must be one topological cycle on the same circle and cover a full
/// turn. The angular sum alone would also accept disconnected duplicate arcs.
fn closed_rim(body: &Body, edges: &[usize], angle: f64, radius: f64, tolerance: f64) -> bool {
    if edges.is_empty() || full_turn_error(angle, radius) > tolerance {
        return false;
    }
    let mut neighbors: std::collections::BTreeMap<u32, Vec<u32>> = std::collections::BTreeMap::new();
    for &i in edges {
        let Some(e) = body.record().edges.get(i) else { return false };
        let [a, b] = e.vertices;
        neighbors.entry(a).or_default().push(b);
        neighbors.entry(b).or_default().push(a);
    }
    if neighbors.values().any(|edges| edges.len() != 2) {
        return false;
    }
    let Some((&start, _)) = neighbors.first_key_value() else { return false };
    let mut todo = vec![start];
    while let Some(v) = todo.pop() {
        if let Some(next) = neighbors.remove(&v) {
            todo.extend(next);
        }
    }
    neighbors.is_empty()
}

fn cylinder_band(body: &Body, face: usize, tolerance: f64, cylinder: &crate::CylinderFace) -> Option<Band> {
    let surface = &body.record().faces.get(face)?.surface;
    let solidcore_record::brep::Surface::Cylinder { frame: original, .. } = surface else { return None };
    let frame = Plane::new(Vec3::from(original.origin), Vec3::from(original.x_axis), Vec3::from(original.y_axis))?;
    let mut rings: [Vec<(usize, f64)>; 2] = [Vec::new(), Vec::new()];
    let mut seam_only = true;
    let axial = Plane::from_normal(cylinder.axis_point, cylinder.axis.vec())?;
    let [low, high] = axial_heights(&frame, &axial, [cylinder.start, cylinder.end]);
    for i in crate::face_edge_indices(body, face) {
        let detail = body.record().edges.get(i)?;
        if detail.uses.len() == 2 && detail.uses.iter().all(|u| u.face as usize == face) {
            continue;
        }
        let circular = exact_circle(body, i).filter(|c| circle_on(&frame, cylinder.radius, tolerance, c));
        if let Some(c) = circular {
            let z = frame.height(c.center);
            let use_on_wall = detail.uses.iter().find(|u| u.face as usize == face)?;
            let forward = !use_on_wall.upper;
            let agrees = ring_axis_agrees(&frame, &Plane::from_normal(c.center, c.axis.vec())?);
            let angle = if forward == agrees { c.angle.abs() } else { -c.angle.abs() };
            if (z - low).abs() <= tolerance {
                rings.first_mut()?.push((i, angle));
                continue;
            }
            if (z - high).abs() <= tolerance {
                rings.last_mut()?.push((i, angle));
                continue;
            }
        }
        seam_only = false;
    }
    let rim = |pieces: Vec<(usize, f64)>, station: f64| {
        let first = pieces.first()?.1.signum();
        if pieces.iter().any(|(_, a)| a.signum() != first) {
            return None;
        }
        let angle = pieces.iter().map(|(_, a)| a.abs()).sum();
        let edges: Vec<_> = pieces.into_iter().map(|(i, _)| i).collect();
        closed_rim(body, &edges, angle, cylinder.radius, tolerance).then_some(Rim { station, edges })
    };
    let [low_edges, high_edges] = rings;
    Some(Band {
        frame: frame.offset(low),
        radius: cylinder.radius,
        height: high - low,
        face,
        rims: [rim(low_edges, 0.0)?, rim(high_edges, high - low)?],
        seam_only,
    })
}

fn neighboring_cap(body: &Body, band: &Band, rim: &Rim, tolerance: f64) -> Option<usize> {
    let edges = body.topology();
    let one = |i| edges.edge_faces(i).into_iter().find(|&f| f != band.face);
    let first = one(*rim.edges.first()?)?;
    if rim.edges.iter().any(|&i| one(i) != Some(first)) {
        return None;
    }
    if !matches!(
        body.record().faces.get(first)?.surface,
        solidcore_record::brep::Surface::Plane { .. } | solidcore_record::brep::Surface::PlaneThrough { .. }
    ) {
        return None;
    }
    let cap = body.planar_face(first)?;
    let end = band.frame.offset(rim.station);
    (ring_plane_offset(&cap, &end, band.radius) <= tolerance).then_some(first)
}

fn same_axis(a: &Band, other: &crate::CylinderFace, tolerance: f64) -> bool {
    let Some(axis) = Plane::from_normal(other.axis_point, other.axis.vec()) else { return false };
    axis_radial_deviation(&a.frame, &axis, [other.start, other.end]) <= tolerance
}

fn simple_stock(body: &Body, outer: &Band, tolerance: f64) -> Option<SimpleStock> {
    if !outer.seam_only
        || body.split_lines().is_some_and(|lines| !lines.is_empty())
        || outer.rims.iter().any(|r| r.edges.len() != 1)
        || !matches!(body.face_count(), 3 | 4)
    {
        return None;
    }
    let [low, high] = &outer.rims;
    let caps = [neighboring_cap(body, outer, low, tolerance)?, neighboring_cap(body, outer, high, tolerance)?];
    if caps[0] == caps[1] {
        return None;
    }
    let bore = if body.face_count() == 4 {
        let id = (0..body.face_count()).find(|&f| f != outer.face && !caps.contains(&f))?;
        let inner_cylinder = crate::topo::exact_cylinder_face(body, id)?;
        let inner = cylinder_band(body, id, tolerance, &inner_cylinder)?;
        if !inner_cylinder.internal
            || !inner.seam_only
            || inner.rims.iter().any(|r| r.edges.len() != 1)
            || inner.radius + tolerance >= outer.radius
            || !same_axis(outer, &inner_cylinder, tolerance)
        {
            return None;
        }
        Some(inner)
    } else {
        None
    };
    // The complete incidence graph must be the two end faces and one or two
    // cylindrical walls. An extra trim, pocket, seam split or hidden cavity
    // cannot qualify even when the bounding box is identical to a tube's.
    for (&cap, outer_rim) in caps.iter().zip(&outer.rims) {
        let mut wanted = outer_rim.edges.clone();
        if let Some(inner) = &bore {
            let inner_rim = inner.rims.iter().find(|rim| neighboring_cap(body, inner, rim, tolerance) == Some(cap))?;
            wanted.extend_from_slice(&inner_rim.edges);
        }
        let mut found = crate::face_edge_indices(body, cap);
        wanted.sort_unstable();
        found.sort_unstable();
        if found != wanted {
            return None;
        }
        let face = body.record().faces.get(cap)?;
        if face.loops.len() != 1 + usize::from(bore.is_some()) || face.loops.iter().any(|l| !matches!(l, Loop::Edges { .. })) {
            return None;
        }
    }
    Some(SimpleStock { caps, bore })
}

/// Prove a tighter bound for an analytic planar disk enclosed by one complete
/// circular edge, such as a blind coaxial bore floor.
fn disk_clearance(body: &Body, face: usize, frame: &Plane, tolerance: f64) -> Option<f64> {
    let face = body.record().faces.get(face)?;
    if !matches!(face.surface, Surface::Plane { .. } | Surface::PlaneThrough { .. }) {
        return None;
    }
    let [Loop::Edges { edges }] = face.loops.as_slice() else { return None };
    let [edge] = edges.as_slice() else { return None };
    let index = edge.edge as usize;
    let circle = exact_circle(body, index)?;
    closed_rim(body, &[index], circle.angle.abs(), circle.radius, tolerance).then(|| disk_radial_bound(frame, circle.center, circle.radius))
}

fn clear_band(body: &Body, band: &Band, profile: Profile, range: [f64; 2], tolerance: f64, free_caps: &[usize]) -> Result<()> {
    for face in 0..body.face_count() {
        if face == band.face || free_caps.contains(&face) {
            continue;
        }
        let sheet = crate::surfaces::face_sheet(body, face)?;
        let [lo, hi] = crate::levels_along(&sheet, &band.frame)?;
        if hi < range[0] - tolerance || lo > range[1] + tolerance {
            continue;
        }
        if let Some(c) = crate::topo::exact_cylinder_face(body, face)
            && same_axis(band, &c, tolerance)
            && c.radius < profile.root() - tolerance
        {
            continue;
        }
        let projection = |axis| crate::levels_along_direction(&sheet, band.frame.origin, axis);
        let clearance = profile.root() - tolerance;
        if projected_radial_bound(projection(band.frame.x)?, projection(band.frame.y)?) < clearance
            || disk_clearance(body, face, &band.frame, tolerance).is_some_and(|bound| bound < clearance)
        {
            continue;
        }
        return Err(invalid(format!(
            "face {face} enters the requested band or its wall clearance; choose an uninterrupted interval with room at both ends"
        )));
    }
    Ok(())
}

/// Knurl an exact cylindrical face, identified by its canonical B-rep index.
/// The result is returned only after validation and lineage checks succeed.
pub fn straight(body: &Body, face: usize, ask: Request) -> Result<Knurled> {
    let ask = KnurlRequest {
        pitch: ask.pitch,
        depth: ask.depth,
        angle_deg: ask.angle_deg,
        offset: ask.offset,
        length: Some(ask.length),
        reverse: ask.reverse,
    };
    crate::guard("straight knurl", || straight_checked(body, face, ask))
}

/// A canonical face index is safe on SolidCore's own records, including its
/// loopback form. A foreign held body would need a backend-defined mapping.
pub fn supports_stock(body: &Body) -> bool {
    body.held_body().is_none() || body.own().is_some()
}

/// Axial-band and groove construction tolerance, shared with the Desktop form.
pub fn band_tolerance(body: &Body) -> f64 {
    2.0 * body.ray_tolerance()
}

pub(crate) fn routed(body: &Body, face: usize, ask: KnurlRequest) -> Result<KnurlResult<Body>> {
    crate::guard("straight knurl", || {
        if !supports_stock(body) {
            return Err(invalid("use a solid owned by the SolidCore kernel"));
        }
        #[cfg(feature = "backend-loopback")]
        let stock;
        #[cfg(feature = "backend-loopback")]
        let loopback = body.own().is_some();
        #[cfg(feature = "backend-loopback")]
        let body = if loopback {
            // The loopback numbers its own record in canonical order. Require
            // that mapping so both the pick and its lineage use those indices.
            let ids = body.held_face_ids(crate::loopback::NAME, &[face]);
            if !ids.is_some_and(|ids| ids.as_slice() == [face as u64]) {
                return Err(invalid("the selected face has no exact loopback mapping"));
            }
            stock = crate::loopback::unhold(body.clone());
            &stock
        } else {
            body
        };
        let Knurled { body, groove_count, effective_pitch, root_diameter, .. } = straight_checked(body, face, ask)?;
        #[cfg(feature = "backend-loopback")]
        let body = if loopback { crate::loopback::hold(crate::loopback::unhold(body)) } else { body };
        Ok(KnurlResult { body, groove_count, effective_pitch, root_diameter })
    })
}

fn check_cancelled() -> Result<()> {
    if crate::watch::cancelled() { Err(crate::watch::cancelled_error("knurl")) } else { Ok(()) }
}

fn straight_checked(body: &Body, face: usize, ask: KnurlRequest) -> Result<Knurled> {
    check_cancelled()?;
    if body.is_mesh() || body.is_surface() || body.shell_count() != 1 || body.material_region_count() != 1 {
        return Err(invalid("select a cylindrical face on one closed solid"));
    }
    if face >= body.face_count() {
        return Err(invalid("the selected face no longer exists on the body"));
    }
    let cylinder = crate::topo::exact_cylinder_face(body, face).ok_or_else(|| invalid("select an exact external cylindrical face"))?;
    if cylinder.internal {
        return Err(invalid("select an external cylinder"));
    }
    let tolerance = band_tolerance(body);
    let band = cylinder_band(body, face, tolerance, &cylinder)
        .ok_or_else(|| invalid("the selected cylinder must have two complete coaxial circular rims"))?;
    if ask.length.is_none() && ask.offset != 0.0 {
        return Err(invalid("full-length mode requires a zero axial offset"));
    }
    if !ask.pitch.is_finite() || ask.pitch <= 0.0 {
        return Err(invalid("pitch must be finite and greater than zero"));
    }
    if !ask.depth.is_finite() || ask.depth <= tolerance {
        return Err(invalid("radial depth must be finite and greater than the body tolerance"));
    }
    if !(0.0 < ask.angle_deg && ask.angle_deg < 180.0) {
        return Err(invalid("included groove angle must be between 0 and 180 degrees"));
    }
    let length = ask.length.unwrap_or(band.height);
    let [lo, hi] = axial_band(band.height, ask.offset, length, ask.reverse, tolerance).map_err(|error| match error {
        AxialRefusal::Range => invalid("offset and length must fit within the cylindrical face"),
        AxialRefusal::Collapsed => invalid("the axial band is smaller than the body tolerance"),
    })?;
    let stock = simple_stock(body, &band, tolerance);
    let full = lo == 0.0 && hi == band.height;
    let interior = lo > 0.0 && hi < band.height;
    // For a tube, retain the original bore face and seam through the stock Boolean.
    let direct = stock.as_ref().filter(|simple| simple.bore.is_none() && (full || interior));
    let algorithm = if direct.is_some() { Algorithm::Direct } else { Algorithm::CompoundCut };
    let profile = Profile::new(band.radius, ask.pitch, ask.depth, ask.angle_deg, tolerance, if direct.is_some() { DIRECT_LIMIT } else { CUT_LIMIT })
        .map_err(refused)?;
    if stock.as_ref().and_then(|s| s.bore.as_ref()).is_some_and(|b| profile.root() - b.radius <= tolerance) {
        return Err(invalid("groove depth leaves insufficient wall over the coaxial bore"));
    }
    let input_validity = crate::validity(body);
    if !input_validity.ok() || !matches!(input_validity.smlib, Some(crate::SmlibCheck::Valid)) {
        return Err(invalid(format!("the input body failed full geometry validation ({input_validity:?})")));
    }
    check_cancelled()?;
    let (result, roles, history) = if let Some(simple) = direct {
        if interior { single_skin::build(body, &band, profile, [lo, hi], tolerance)? } else { direct::build(&band, simple, profile, tolerance)? }
    } else {
        let mut free = Vec::new();
        let mut range = [lo, hi];
        if !interior {
            let Some(simple) = &stock else { return Err(invalid("leave clearance from the rims on a body with shoulders or other adjacent faces")) };
            if lo == 0.0 {
                free.push(simple.caps[0]);
                range[0] -= 2.0 * tolerance;
            }
            if hi == band.height {
                free.push(simple.caps[1]);
                range[1] += 2.0 * tolerance;
            }
        }
        clear_band(body, &band, profile, range, tolerance, &free)?;
        compound_cut(body, &band, profile, range)?
    };
    let validity = crate::validity(&result);
    if !validity.ok() || !matches!(validity.smlib, Some(crate::SmlibCheck::Valid)) || !result.validity().is_empty() || result.lumps()?.len() != 1 {
        return Err(invalid(format!("the {algorithm:?} construction did not produce one valid closed solid ({validity:?})")));
    }
    let before = body.volume_at(tolerance).ok_or_else(|| invalid("cannot measure the stock volume"))?;
    let after = result.volume_at(tolerance).ok_or_else(|| invalid("cannot measure the knurled volume"))?;
    let (expected, bound) = profile.removal_volume([lo, hi]);
    if !(after > 0.0 && before > after && (before - after - expected).abs() <= bound) {
        return Err(invalid(format!("the {algorithm:?} construction removed an unexpected volume")));
    }
    history.check(&result, &[body])?;
    let counts = [(body.face_count(), body.edge_count())];
    let result = if algorithm == Algorithm::Direct {
        let mut sources = history.face_sources(&[body]);
        for (source, face) in sources.iter_mut().zip(&history.faces) {
            if face.change != Change::Kept && !matches!(source, Some(crate::FaceSource::Imported { .. })) {
                *source = None;
            }
        }
        result.with_face_sources(Some(Arc::new(sources))).inherit_regularization_protection(body)
    } else {
        result
    };
    let result = result.with_checked_history(Some(history), &counts);
    let root_diameter = Vec2::new(profile.root(), 0.0).dist(Vec2::new(-profile.root(), 0.0));
    Ok(Knurled {
        body: result,
        algorithm,
        groove_count: profile.count(),
        effective_pitch: profile.effective_pitch(),
        root_diameter,
        groove_faces: roles,
    })
}

fn extrude(frame: &Plane, region: Region2, [lo, hi]: [f64; 2]) -> Result<Body> {
    let mut made = crate::extrude(frame, &[region], lo, hi)?;
    if made.len() != 1 {
        return Err(invalid("the extrusion did not build one solid"));
    }
    made.pop().ok_or_else(|| invalid("the extrusion was empty"))
}

fn tool_role(count: u32, index: u32, origin: FaceOrigin) -> Option<GrooveFace> {
    let side = match origin {
        FaceOrigin::Profile { segment: 0 } => SideOfGroove::FirstFlank,
        FaceOrigin::Profile { segment: 2 } => SideOfGroove::SecondFlank,
        FaceOrigin::Cap { end: false } => SideOfGroove::Start,
        FaceOrigin::Cap { end: true } => SideOfGroove::End,
        _ => return None,
    };
    Some(GrooveFace { count, index, side })
}

fn compound_cut(body: &Body, band: &Band, profile: Profile, range: [f64; 2]) -> Result<(Body, Vec<Option<GrooveFace>>, History)> {
    // The tool's outer arc must be outside the stock's tolerance zone. The
    // profile proves the extended prisms are disjoint even at the wrap seam.
    let (radius, mouth) = profile.cutter_envelope().map_err(refused)?;
    let tools = (0..profile.count())
        .map(|i| {
            check_cancelled()?;
            extrude(&band.frame, profile.cutter(i, radius, mouth), range)
        })
        .collect::<Result<Vec<_>>>()?;
    check_cancelled()?;
    let compound = crate::join_apart(&tools)?.ok_or_else(|| invalid("could not assemble the disjoint cutting tools"))?;
    let owners = compound.history().ok_or_else(|| invalid("the compound did not provide exact tool ancestry"))?;
    let tool_roles: Vec<_> = owners
        .faces
        .iter()
        .map(|f| {
            let [FaceOrigin::Face { operand, face }] = f.origins.as_slice() else { return None };
            let seed = tools.get(*operand)?.history()?.faces.get(*face)?;
            seed.origins.iter().find_map(|&origin| tool_role(profile.count(), *operand as u32, origin))
        })
        .collect();
    let output = crate::boolean(body, &compound, BoolOp::Cut)?.ok_or_else(|| invalid("the cut removed the whole stock"))?;
    let mut history = output.history().cloned().ok_or_else(|| invalid("the Boolean did not provide exact stock ancestry"))?;
    let role = |origin| match origin {
        FaceOrigin::Face { operand: 1, face } => tool_roles.get(face).copied().flatten(),
        _ => None,
    };
    let remap = |origin| match origin {
        FaceOrigin::Face { operand: 0, .. } | FaceOrigin::Edge { operand: 0, .. } | FaceOrigin::Offset { operand: 0, .. } => Some(origin),
        _ => role(origin).map(|r| FaceOrigin::Profile { segment: r.segment() }),
    };
    let mut roles = Vec::new();
    for face in &mut history.faces {
        let mut assigned = face.origins.iter().filter_map(|&origin| role(origin));
        let source = assigned.next();
        if assigned.any(|other| Some(other) != source) {
            return Err(invalid("a result face has ambiguous groove ancestry"));
        }
        let kept_stock = face.origins.iter().any(|o| matches!(o, FaceOrigin::Face { operand: 0, .. }));
        if source.is_none() && !kept_stock {
            return Err(invalid("a cut face could not be identified from exact ancestry"));
        }
        roles.push(source);
        face.origins = face.origins.iter().filter_map(|&o| remap(o)).collect();
        if !kept_stock {
            face.change = Change::Generated;
        }
    }
    for edge in &mut history.edges {
        edge.origins = edge
            .origins
            .iter()
            .filter_map(|o| match o {
                EdgeOrigin::Edge { operand: 0, .. } => Some(o.clone()),
                EdgeOrigin::Meet { a, b } => Some(EdgeOrigin::meet(
                    Side::new(a.origins().iter().filter_map(|&o| remap(o)))?,
                    Side::new(b.origins().iter().filter_map(|&o| remap(o)))?,
                )),
                _ => None,
            })
            .collect();
        if edge.origins.is_empty()
            && let [a, b] = edge.faces.as_slice()
            && (roles.get(*a).is_some_and(Option::is_some) || roles.get(*b).is_some_and(Option::is_some))
        {
            let side = |f: usize| Side::new(history.faces.get(f)?.origins.iter().copied());
            if let (Some(a), Some(b)) = (side(*a), side(*b))
                && a != b
            {
                edge.origins.push(EdgeOrigin::meet(a, b));
            }
        }
    }
    history.operands = 1;
    Ok((output, roles, history))
}
