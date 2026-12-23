//! Measure one stock box with a row of through holes. History identifies the
//! profile and expected dimensions. Only the final B-rep supplies the reading.
use solidcraft_doc::{Document, FeatureKind, HoleKind, PatternKind, expr::Kind};
use solidcraft_engine::Session;
use solidcraft_kernel::{self as kernel, CylinderFace, FaceSurface, affine::distance_along};

type Result<T> = std::result::Result<T, String>;

#[derive(Debug)]
pub(crate) struct Report {
    pub margin: f64,
    /// Zero-based station of the minimum. Ties choose the first station,
    /// then the first side in left/right/front/back order.
    pub slot: usize,
    pub side: &'static str,
    /// Top rim centers in increasing X.
    pub centers: Vec<[f64; 3]>,
    pub diameter: f64,
}

// Conformance tolerance for matching dimensions, never for passing a requirement.
fn same(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-6
}

struct Profile {
    count: f64,
    pitch: f64,
    diameter: f64,
    size: [f64; 3],
}

fn profile(session: &Session) -> Result<Profile> {
    let [stock, seed, row] = session.doc.features.as_slice() else {
        return Err("edge_margin needs one box, a through hole and its rectangular pattern".into());
    };
    if session.doc.features.iter().any(|f| f.suppressed) || session.model.results.iter().any(|r| r.error.is_some() || r.warning.is_some()) {
        return Err("edge_margin needs a fully rebuilt row".into());
    }
    let FeatureKind::Box { turn: None, length, width, height, .. } = &stock.kind else {
        return Err("expected axis-aligned box stock".into());
    };
    let FeatureKind::Hole {
        hole: HoleKind::Simple,
        depth: None,
        to: None,
        to_ref: None,
        points: None,
        thread: None,
        diameter,
        direction: [dx, dy, dz],
        ..
    } = &seed.kind
    else {
        return Err("expected a simple through hole".into());
    };
    let FeatureKind::Pattern {
        features,
        pattern: PatternKind::Rectangular { dir1, count1, spacing1, dir2: None, reversed: false, skip, skip_members, .. },
        ..
    } = &row.kind
    else {
        return Err("expected a one-direction rectangular pattern".into());
    };
    if features.as_slice() != [seed.id] || !skip.is_empty() || !skip_members.is_empty() || [dir1.x, dir1.y, dir1.z] != [1.0, 0.0, 0.0] {
        return Err("expected only the seed hole repeated along +X without skips".into());
    }
    let (params, errors) = session.doc.param_values();
    if let Some((name, error)) = errors.first_key_value() {
        return Err(format!("{name}: {error}"));
    }
    let eval = |text: &str, kind| Document::eval_in(&params, text, kind).map_err(|e| e.to_string());
    if [eval(dx, Kind::Unitless)?, eval(dy, Kind::Unitless)?, eval(dz, Kind::Unitless)?] != [0.0, 0.0, -1.0] {
        return Err("expected drilling along -Z".into());
    }
    Ok(Profile {
        count: eval(count1, Kind::Unitless)?,
        pitch: eval(spacing1, Kind::Length)?,
        diameter: eval(diameter, Kind::Length)?,
        size: [eval(length, Kind::Length)?, eval(width, Kind::Length)?, eval(height, Kind::Length)?],
    })
}

struct Stock {
    left: f64,
    right: f64,
    front: f64,
    back: f64,
    top: f64,
}

fn vertical(wall: &CylinderFace) -> bool {
    let lateral = wall.axis.x.abs().max(wall.axis.y.abs());
    lateral <= 128.0 * f64::EPSILON
        && (wall.axis.z.abs() - 1.0).abs() <= 128.0 * f64::EPSILON
        && lateral * wall.start.abs().max(wall.end.abs()) <= 1e-9
}

fn surfaces(body: &kernel::Body, profile: &Profile) -> Result<(Stock, Vec<CylinderFace>)> {
    if !(1.0..=128.0).contains(&profile.count) || body.face_count() as f64 != 6.0 + profile.count {
        return Err("expected six stock faces and one cylindrical wall per hole".into());
    }
    let mut planes = [None; 6];
    let mut holes = Vec::new();
    for i in 0..body.face_count() {
        match kernel::face_surface(body, i) {
            Some(FaceSurface::Plane { normal, point }) => {
                let (slot, value) = match [normal.x, normal.y, normal.z] {
                    [-1.0, 0.0, 0.0] => (0, point.x),
                    [1.0, 0.0, 0.0] => (1, point.x),
                    [0.0, -1.0, 0.0] => (2, point.y),
                    [0.0, 1.0, 0.0] => (3, point.y),
                    [0.0, 0.0, -1.0] => (4, point.z),
                    [0.0, 0.0, 1.0] => (5, point.z),
                    _ => return Err("stock has a slanted plane".into()),
                };
                if !value.is_finite() || planes.get_mut(slot).ok_or("invalid side")?.replace(value).is_some() {
                    return Err("expected one finite plane per side of the stock".into());
                }
            }
            Some(FaceSurface::Cylinder { .. }) => {
                let wall = kernel::exact_cylinder_face(body, i).ok_or("cannot certify the bore wall")?;
                if !wall.internal
                    // Recovered unit axes can carry a few ULPs of tilt.
                    // Bound both direction error and lateral drift over
                    // the full distance from the kernel's axis origin.
                    || !vertical(&wall)
                    || wall.radius <= 0.0
                    || !same(2.0 * wall.radius, profile.diameter)
                    || kernel::cylinder_between_rims(body, i).is_none()
                {
                    return Err("expected vertical internal cylinders of the specified diameter with circular rims".into());
                }
                holes.push(wall);
            }
            _ => return Err("unexpected surface on the drilled stock".into()),
        }
    }
    let [Some(left), Some(right), Some(front), Some(back), Some(bottom), Some(top)] = planes else {
        return Err("incomplete outer stock".into());
    };
    let [length, width, height] = profile.size;
    if left != -right
        || front != -back
        || bottom != 0.0
        || right <= 0.0
        || back <= 0.0
        || top <= 0.0
        || !same(2.0 * right, length)
        || !same(2.0 * back, width)
        || !same(top, height)
    {
        return Err("rebuilt stock must match the centered box with its base at Z=0".into());
    }
    if holes.is_empty() || holes.len() as f64 != profile.count {
        return Err("rebuilt hole count differs from the pattern".into());
    }
    Ok((Stock { left, right, front, back, top }, holes))
}

impl Stock {
    fn gap(&self, wall: &CylinderFace) -> Result<(f64, &'static str)> {
        let origin: [f64; 3] = wall.axis_point.into();
        let axis = wall.axis.vec().into();
        let [x, y, _] = origin;
        let lower = [x, y, 0.0];
        let upper = [x, y, self.top];
        let a = distance_along(origin, axis, lower);
        let b = distance_along(origin, axis, upper);
        if !same(a.min(b), wall.start) || !same(a.max(b), wall.end) {
            return Err("bore does not span the stock thickness".into());
        }
        // For a vertical through bore, the closest point on each side plane
        // is opposite the axis at any interior height. Check which side of
        // the wall the point is on before using the kernel's unsigned gap.
        let middle = kernel::points::point_bounds_center([lower, upper]).ok_or("invalid hole axis")?;
        let [_, _, z] = middle;
        let mut best = None;
        for (side, point, normal) in [
            ("left", [self.left, y, z], [-1.0, 0.0, 0.0]),
            ("right", [self.right, y, z], [1.0, 0.0, 0.0]),
            ("front", [x, self.front, z], [0.0, -1.0, 0.0]),
            ("back", [x, self.back, z], [0.0, 1.0, 0.0]),
        ] {
            let distance = distance_along(middle, normal, point);
            if !distance.is_finite() || distance <= wall.radius {
                return Err("bore crosses or touches the stock edge".into());
            }
            let clearance = wall.off(point.into());
            if !clearance.is_finite() || clearance <= 0.0 {
                return Err("cannot certify the bore clearance".into());
            }
            if best.is_none_or(|(gap, _)| clearance < gap) {
                best = Some((clearance, side));
            }
        }
        best.ok_or_else(|| "no measurable stock side".into())
    }
}

pub(crate) fn measure(session: &Session) -> Result<Report> {
    let profile = profile(session)?;
    let state = session.model.state();
    let [solid] = state.bodies.as_slice() else {
        return Err("edge_margin needs a single body".into());
    };
    // The manifold test runs a kernel operation with its own guard. Finish
    // that operation before entering the guard for the geometric queries.
    if solid.body.is_mesh() || !solid.body.is_manifold_solid().map_err(|e| e.to_string())? {
        return Err("edge_margin needs a closed B-rep solid".into());
    }
    kernel::runtime::guarded_refusable("SolidScript edge_margin", "unsupported profile", || measure_row(&solid.body, &profile))
        .map_err(|e| e.to_string())?
}

fn measure_row(body: &kernel::Body, profile: &Profile) -> Result<Report> {
    let (stock, mut holes) = surfaces(body, profile)?;
    holes.sort_by(|a, b| a.axis_point.x.total_cmp(&b.axis_point.x));
    let first = holes.first().ok_or("no bore walls")?;
    let diameter = 2.0 * first.radius;
    let mut centers = Vec::with_capacity(holes.len());
    let mut best = None;
    for (index, wall) in holes.iter().enumerate() {
        if !same(wall.axis_point.y, first.axis_point.y) || !same(wall.radius, first.radius) {
            return Err("bore walls are not a uniform row along X".into());
        }
        let (gap, side) = stock.gap(wall)?;
        if best.is_none_or(|(minimum, _, _)| gap < minimum) {
            best = Some((gap, index, side));
        }
        centers.push([wall.axis_point.x, wall.axis_point.y, stock.top]);
    }
    let (margin, slot, side) = best.ok_or("no measured bore gap")?;
    for (a, b) in centers.iter().zip(centers.iter().skip(1)) {
        let step = distance_along(*a, [1.0, 0.0, 0.0], *b);
        if step <= diameter || !same(step, profile.pitch) {
            return Err("rebuilt holes overlap, touch or differ from the specified pitch".into());
        }
    }
    Ok(Report { margin, slot, side, centers, diameter })
}
