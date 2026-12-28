//! Whether a bead is clear of a part, proved from the two bodies' own faces and edges: a boolean
//! that finds nothing shared was most of a straight fillet's time (34 ms of it, W202). Only a yes
//! counts; anything not proved here is left to the boolean.
//!
//! A bead lies behind the planes of its box and of its own flat faces, and beside its own
//! cylinders (a ring round a rod). A part none of whose faces reaches past one of those towards the
//! bead has no face in it, so the bead lies wholly inside or wholly outside that part, and one point
//! says which.

use cad_geom::det::DetMath;
use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::{Body, EdgeCurveKind, FaceSurface, PointClass, face_surface};

use super::{arr, cross, dot, vadd, vscale, vsub, vunit};

type P3 = [f64; 3];

/// How far two surfaces that only touch may read past each other (mm): the rounding of their
/// numbers, a hundredth of the weld tools' 0.01 mm.
const SLACK: f64 = 1e-4;

/// A circle, or the arc of one an edge runs along: its centre, its axis (the edge turns
/// counter-clockwise about it), radius and angle, and the way to its start.
struct Arc {
    center: P3,
    axis: P3,
    radius: f64,
    span: f64,
    start: P3,
}

/// An edge of a face: points along it, how far off it the lines between them may run, and its arc
/// where it is one.
struct Rim {
    points: Vec<P3>,
    off: f64,
    arc: Option<Arc>,
}

impl Rim {
    /// How far the edge reaches along `way` (a unit vector), never less.
    fn reach(&self, way: P3) -> f64 {
        let far = self.points.iter().map(|&p| dot(p, way)).fold(f64::NEG_INFINITY, f64::max);
        let Some(arc) = &self.arc else { return far + self.off };
        // (its farthest point is the circle's own, where the arc holds it, else an end)
        let Some(out) = vunit(vsub(way, vscale(arc.axis, dot(way, arc.axis)))) else { return far };
        let turn = dot(out, cross(arc.axis, arc.start)).det_atan2(dot(out, arc.start)).rem_euclid(std::f64::consts::TAU);
        if turn <= arc.span + 1e-9 { far.max(dot(vadd(arc.center, vscale(out, arc.radius)), way)) } else { far }
    }

    /// Whether the edge is a circle, or an arc of one, round the axis `line`.
    fn round(&self, line: &Line) -> bool {
        self.arc.as_ref().is_some_and(|arc| line.along(arc.center, arc.axis))
    }

    /// How far off the axis `line` the edge reaches at most (never less), and at least (never more).
    fn radii(&self, line: &Line) -> [f64; 2] {
        let most = self.points.iter().map(|&p| line.off(p)).fold(0.0, f64::max);
        if self.round(line) {
            return [most, self.points.iter().map(|&p| line.off(p)).fold(f64::INFINITY, f64::min)];
        }
        let nearest = |p: P3, q: P3| {
            let (a, d) = (line.across(p), vsub(line.across(q), line.across(p)));
            let t = if dot(d, d) > 0.0 { (-dot(a, d) / dot(d, d)).clamp(0.0, 1.0) } else { 0.0 };
            let near = vadd(a, vscale(d, t));
            dot(near, near).sqrt()
        };
        let least = self.points.windows(2).map(|w| nearest(w[0], w[1])).fold(f64::INFINITY, f64::min);
        // (an arc that is not round this axis: as its points say, to their lines' own error)
        [most + self.off, least - self.off]
    }
}

/// An axis: a point on it and its way (a unit vector).
struct Line {
    at: P3,
    way: P3,
}

impl Line {
    /// The way from the axis to `p`, square to it.
    fn across(&self, p: P3) -> P3 {
        let w = vsub(p, self.at);
        vsub(w, vscale(self.way, dot(w, self.way)))
    }

    fn off(&self, p: P3) -> f64 {
        let w = self.across(p);
        dot(w, w).sqrt()
    }

    /// Whether the axis through `p` along `way` is this one.
    fn along(&self, p: P3, way: P3) -> bool {
        dot(way, self.way).abs() > 1.0 - 1e-12 && self.off(p) <= SLACK
    }
}

/// A body's faces as they are read here: each face's surface and its edges. `None` where a face is
/// not a plane, cylinder, cone or torus, or an edge is not read.
struct Skin<'b> {
    body: &'b Body,
    faces: Vec<(FaceSurface, Vec<Rim>)>,
}

impl<'b> Skin<'b> {
    fn of(body: &'b Body) -> Option<Self> {
        let surfaces = (0..body.face_count()).map(|f| face_surface(body, f)).collect::<Option<Vec<FaceSurface>>>()?;
        let mut faces: Vec<(FaceSurface, Vec<Rim>)> = surfaces.into_iter().map(|s| (s, Vec::new())).collect();
        // (`Body::edge_faces_and_points` runs its lines this close to a curved edge)
        let chord = (body.size() * 1e-3).max(1e-4);
        for (e, (on, points)) in body.edge_faces_and_points().into_iter().enumerate() {
            let points: Vec<P3> = points.into_iter().map(arr).collect();
            let first = *points.first()?;
            for f in on {
                let (off, arc) = match body.edge_curve_kind(e) {
                    EdgeCurveKind::Line => (0.0, None),
                    EdgeCurveKind::Circle { center, axis, radius, span } => {
                        let center = arr(center);
                        (chord, Some(Arc { center, axis: arr(axis.vec()), radius, span, start: vunit(vsub(first, center))? }))
                    }
                    _ => (chord, None),
                };
                faces.get_mut(f as usize)?.1.push(Rim { points: points.clone(), off, arc });
            }
        }
        faces.iter().all(|(_, rims)| !rims.is_empty()).then_some(Self { body, faces })
    }

    /// Whether face `f` holds `p`.
    fn holds(&self, f: usize, p: P3) -> bool {
        !matches!(self.body.point_lies_on_face(f, p.into(), SLACK), Ok(None))
    }

    /// How far face `f` reaches along `way`, never less: a flat, round or conical face reaches
    /// farthest on its edges, since it runs in straight lines from edge to edge (but for a cone's own
    /// point). `None` for a torus.
    fn reach(&self, f: usize, way: P3) -> Option<f64> {
        let (surface, rims) = self.faces.get(f)?;
        match *surface {
            FaceSurface::Plane { .. } | FaceSurface::Cylinder { .. } => {}
            FaceSurface::Cone { apex, .. } if !self.holds(f, arr(apex)) => {}
            _ => return None,
        }
        Some(rims.iter().map(|r| r.reach(way)).fold(f64::NEG_INFINITY, f64::max))
    }

    /// How far off the axis `line` face `f` reaches at most (never less) and at least (never more),
    /// each `None` where it is not read.
    fn radii(&self, f: usize, line: &Line) -> [Option<f64>; 2] {
        let Some((surface, rims)) = self.faces.get(f) else { return [None; 2] };
        let edges = rims.iter().map(|r| r.radii(line)).fold([0.0_f64, f64::INFINITY], |[most, least], [m, l]| [most.max(m), least.min(l)]);
        match *surface {
            FaceSurface::Plane { normal, point } => {
                let (n, p) = (arr(normal.vec()), arr(point));
                let square = dot(n, line.way);
                let least = if square.abs() > 1.0 - 1e-12 {
                    // (across the axis: nearest on an edge, unless the axis passes through the face)
                    let foot = vadd(line.at, vscale(line.way, dot(vsub(p, line.at), n) / square));
                    if self.holds(f, foot) { 0.0 } else { edges[1] }
                } else if square.abs() < 1e-12 {
                    dot(vsub(p, line.at), n).abs()
                } else {
                    return [Some(edges[0]), None];
                };
                [Some(edges[0]), Some(least)]
            }
            FaceSurface::Cylinder { origin, axis, radius } if line.along(arr(origin), arr(axis.vec())) => [Some(radius); 2],
            FaceSurface::Cylinder { .. } => [Some(edges[0]), None],
            FaceSurface::Cone { apex, axis, .. } if !self.holds(f, arr(apex)) => {
                [Some(edges[0]), line.along(arr(apex), arr(axis.vec())).then_some(edges[1])]
            }
            // a convex or concave ring's face: farthest and nearest on an edge, or on the torus' own
            // widest and narrowest circles where the face holds them
            FaceSurface::Torus { center, axis, major, minor } if line.along(arr(center), arr(axis.vec())) => {
                let Some(out) = rims.iter().flat_map(|r| &r.points).find_map(|&p| vunit(line.across(p))) else { return [None; 2] };
                let on = |r: f64| self.holds(f, vadd(arr(center), vscale(out, r)));
                [Some(if on(major + minor) { major + minor } else { edges[0] }), Some(if on(major - minor) { major - minor } else { edges[1] })]
            }
            _ => [None; 2],
        }
    }
}

/// The planes and the round skins the whole of a part lies under, for a bead whose own faces are not
/// flat or round (a curved bead's are ruled between fitted curves): it is proved clear of the part cell
/// by cell, each cell with the whole part behind one plane (W205).
pub(super) struct Under {
    planes: Vec<(P3, f64)>,
    rounds: Vec<(Line, f64)>,
}

impl Under {
    /// `None` for a part with a face that is not flat or round, whose edges do not bound how far it
    /// reaches.
    pub(super) fn of(part: &Body) -> Option<Self> {
        let skin = Skin::of(part)?;
        let ruled = |s: &FaceSurface| matches!(s, FaceSurface::Plane { .. } | FaceSurface::Cylinder { .. });
        if !skin.faces.iter().all(|(s, _)| ruled(s)) {
            return None;
        }
        // a flat or round face reaches farthest on its edges; an edge is held itself, or by a face it
        // lies on whose whole surface is (a cope's foot, on the tube's skin)
        let held = |face: &dyn Fn(&FaceSurface) -> bool, edge: &dyn Fn(&Rim) -> bool| {
            let beside = |rim: &Rim| skin.faces.iter().any(|(s, rims)| face(s) && rims.iter().any(|r| r.points == rim.points));
            skin.faces.iter().all(|(s, rims)| face(s) || rims.iter().all(|rim| edge(rim) || beside(rim)))
        };
        let (mut planes, mut rounds) = (Vec::new(), Vec::new());
        for (surface, _) in &skin.faces {
            match *surface {
                FaceSurface::Plane { normal, point } => {
                    let n = arr(normal.vec());
                    let level = dot(arr(point), n);
                    let face = |s: &FaceSurface| match *s {
                        FaceSurface::Plane { normal, point } => dot(arr(normal.vec()), n).abs() > 1.0 - 1e-12 && dot(arr(point), n) <= level + SLACK,
                        FaceSurface::Cylinder { origin, axis, radius } => {
                            dot(arr(axis.vec()), n).abs() < 1e-9 && dot(arr(origin), n) + radius <= level + SLACK
                        }
                        _ => false,
                    };
                    if held(&face, &|rim: &Rim| rim.reach(n) <= level + SLACK) {
                        planes.push((n, level));
                    }
                }
                FaceSurface::Cylinder { origin, axis, radius } => {
                    let line = Line { at: arr(origin), way: arr(axis.vec()) };
                    let face = |s: &FaceSurface| match *s {
                        FaceSurface::Cylinder { origin, axis, radius: r } => line.along(arr(origin), arr(axis.vec())) && r <= radius + SLACK,
                        _ => false,
                    };
                    if held(&face, &|rim: &Rim| rim.radii(&line)[0] <= radius + SLACK) {
                        rounds.push((line, radius));
                    }
                }
                _ => {}
            }
        }
        Some(Self { planes, rounds })
    }

    /// Whether a bead that lies in `cells` (each the corners of a piece of it) shares nothing with the
    /// part: each cell has the whole part behind one plane, a face's or one that touches its round skin.
    /// `slack`: how far (mm) a corner may read behind that plane.
    pub(super) fn clear_of(&self, cells: &[Vec<Vec3>], slack: f64) -> bool {
        !cells.is_empty() && cells.iter().all(|cell| self.out_of(cell, slack))
    }

    fn out_of(&self, cell: &[Vec3], slack: f64) -> bool {
        self.planes.iter().any(|(n, level)| cell.iter().all(|p| dot(arr(*p), *n) >= level - slack))
            || self.rounds.iter().any(|(line, radius)| {
                let across: Vec<P3> = cell.iter().map(|p| line.across(arr(*p))).collect();
                let far = |w: &P3| dot(*w, *w).sqrt();
                // touching the skin under the cell's nearest corners
                let nearest = across.iter().map(far).fold(f64::INFINITY, f64::min);
                let near = across.iter().filter(|w| far(w) <= nearest + 2.0 * slack).filter_map(|w| vunit(*w));
                let Some(out) = vunit(near.fold([0.0; 3], vadd)) else { return false };
                across.iter().all(|w| dot(*w, out) >= radius - slack)
            })
    }
}

/// Whether `bead` is proved to share no volume with `part`; `false` where that is not proved.
pub(super) fn clear(bead: &Body, part: &Body) -> bool {
    let _span = solidcraft_profile::span("weld", "bead_clear");
    proved(bead, part).unwrap_or(false)
}

fn proved(bead: &Body, part: &Body) -> Option<bool> {
    let (own, other) = (Skin::of(bead)?, Skin::of(part)?);
    let (box_of, part_box) = (bead.exact_bounds().ok()?, part.exact_bounds().ok()?);
    // the planes the whole bead lies behind: the way out of each, and how far along it
    let mut behind: Vec<(P3, f64)> = Vec::new();
    let (lo, hi) = (arr(box_of.min), arr(box_of.max));
    for k in 0..3 {
        let mut way = [0.0; 3];
        way[k] = 1.0;
        behind.extend([(way, hi[k]), (vscale(way, -1.0), -lo[k])]);
    }
    // the cylinders it lies beside: the axis, the radius, and whether outside it
    let mut beside: Vec<(Line, f64, bool)> = Vec::new();
    for (surface, _) in &own.faces {
        match *surface {
            FaceSurface::Plane { normal, point } => {
                let n = arr(normal.vec());
                let level = dot(arr(point), n);
                if (0..own.faces.len()).all(|f| own.reach(f, n).is_some_and(|r| r <= level + SLACK)) {
                    behind.push((n, level));
                }
            }
            FaceSurface::Cylinder { origin, axis, radius } => {
                let line = Line { at: arr(origin), way: arr(axis.vec()) };
                let radii: Vec<[Option<f64>; 2]> = (0..own.faces.len()).map(|f| own.radii(f, &line)).collect();
                if radii.iter().all(|[_, least]| least.is_some_and(|r| r >= radius - SLACK)) {
                    beside.push((line, radius, true));
                } else if radii.iter().all(|[most, _]| most.is_some_and(|r| r <= radius + SLACK)) {
                    beside.push((line, radius, false));
                }
            }
            _ => {}
        }
    }
    let away = |f: usize| {
        behind.iter().any(|&(way, level)| other.reach(f, vscale(way, -1.0)).is_some_and(|r| r <= SLACK - level))
            || beside.iter().any(|(line, radius, outside)| {
                let [most, least] = other.radii(f, line);
                if *outside { most.is_some_and(|r| r <= radius + SLACK) } else { least.is_some_and(|r| r >= radius - SLACK) }
            })
    };
    if !(0..other.faces.len()).all(away) {
        return Some(false);
    }
    // no face of the part in the bead: a point of the bead off the part says it is all outside
    let (lo, hi) = (arr(part_box.min), arr(part_box.max));
    let middles: Vec<P3> = own
        .faces
        .iter()
        .flat_map(|(_, rims)| rims)
        .filter_map(|r| match r.points.as_slice() {
            [p, q] => Some(vscale(vadd(*p, *q), 0.5)),
            points => points.get(points.len() / 2).copied(),
        })
        .collect();
    if middles.iter().any(|p| (0..3).any(|k| p[k] < lo[k] - SLACK || p[k] > hi[k] + SLACK)) {
        return Some(true);
    }
    middles.iter().find_map(|&p| match part.classify_point(p.into()) {
        Ok(PointClass::Outside) => Some(true),
        Ok(PointClass::OnBoundary) => None,
        Ok(PointClass::Inside) | Err(_) => Some(false),
    })
}
