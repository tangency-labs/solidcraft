//! Whether a bead is clear of a part, proved from the two bodies' own faces and edges: a boolean
//! that finds nothing shared was most of a straight fillet's time (34 ms of it, W202). Only a yes
//! counts; anything not proved here is left to the boolean.
//!
//! A bead lies behind the planes of its box and of its own flat faces, and beside its own
//! cylinders (a ring round a rod). A part none of whose faces reaches past one of those towards the
//! bead has no face in it, so the bead lies wholly inside or wholly outside that part, and one point
//! says which.

use std::sync::OnceLock;

use cad_geom::UnitVec3;
use cad_geom::det::DetMath;
use solidcraft_geom::bspline::CurveN;
use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::api::record::brep::{Curve as RecordCurve, Surface};
use solidcraft_kernel::{Body, EdgeCurve, EdgeCurveKind, FaceSurface, PointClass, face_surface};
use solidcraft_weld_curved::slack;

use super::{arr, cross, dot, vadd, vscale, vsub, vunit};

type P3 = [f64; 3];

/// How far two surfaces that only touch may read past each other (mm): the rounding of their
/// numbers, a hundredth of the weld tools' 0.01 mm.
const SLACK: f64 = 1e-4;
/// How near (mm) the lines read along a part's edges run to them, where a bead is told clear of the
/// part face by face ([`Patch`]): a tenth of the weld tools' 0.01 mm.
const FINE: f64 = 1e-3;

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
    /// The faces it lies on.
    on: Vec<u32>,
    /// The edge's own tolerance (mm), where the kernel gives one: how far its curve may lie off the faces it is on.
    tol: Option<f64>,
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
        // (an arc in a plane along the axis, as a convex or concave face ends in from toe to toe)
        if let Some(arc) = self.arc.as_ref().filter(|arc| dot(arc.axis, line.way).abs() < 1e-12) {
            return line.radii_in_plane(arc.axis, arc.center, |way| self.reach(way));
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

    /// How far off the axis what lies in the plane through `at` with the normal `n` reaches at most and at least, the plane running
    /// along the axis: by how far it reaches each way across the axis (`reach`, a unit vector's), and how far off that the plane is.
    fn radii_in_plane(&self, n: P3, at: P3, reach: impl Fn(P3) -> f64) -> [f64; 2] {
        let (off, aside) = (dot(vsub(at, self.at), n), cross(n, self.way));
        let [far, back] = [aside, vscale(aside, -1.0)].map(|way| reach(way) - dot(self.at, way));
        let (most, least) = (far.max(back), (-far).max(-back).max(0.0));
        [most, least].map(|by| (off * off + by * by).sqrt())
    }

    /// The way out from the axis to where `points` come nearest it: to those within `near` of the
    /// nearest. `None` for a point on the axis.
    fn towards(&self, points: &[P3], near: f64) -> Option<P3> {
        let nearest = points.iter().map(|&p| self.off(p)).fold(f64::INFINITY, f64::min);
        let close = points.iter().filter(|&&p| self.off(p) <= nearest + near).filter_map(|&p| vunit(self.across(p)));
        vunit(close.fold([0.0; 3], vadd))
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
            let tol = body.edge_tolerance(e);
            for &f in &on {
                let (off, arc) = match body.edge_curve_kind(e) {
                    EdgeCurveKind::Line => (0.0, None),
                    EdgeCurveKind::Circle { center, axis, radius, span } => {
                        let center = arr(center);
                        (chord, Some(Arc { center, axis: arr(axis.vec()), radius, span, start: vunit(vsub(first, center))? }))
                    }
                    _ => (chord, None),
                };
                faces.get_mut(f as usize)?.1.push(Rim { points: points.clone(), off, arc, on: on.clone(), tol });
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

    /// [`Rim::radii`], an edge that lies on a cylinder round the axis at that one's radius, within its own tolerance: the arc a
    /// length of a ring starts from is held as no circle under it, and the lines between its points come nearer the axis than
    /// it does. Where the kernel gives no tolerance, the edge keeps [`Rim::radii`].
    fn rim_radii(&self, rim: &Rim, line: &Line) -> [f64; 2] {
        let round = |f: &u32| match self.faces.get(*f as usize)?.0 {
            FaceSurface::Cylinder { origin, axis, radius } if line.along(arr(origin), arr(axis.vec())) => Some(radius),
            _ => None,
        };
        let on_it = |r: &f64| rim.points.iter().all(|&p| (line.off(p) - r).abs() <= SLACK);
        match (rim.on.iter().find_map(round).filter(on_it), rim.tol) {
            (Some(r), Some(tol)) => [r + tol, r - tol],
            _ => rim.radii(line),
        }
    }

    /// How far off the axis `line` face `f` reaches at most (never less) and at least (never more),
    /// each `None` where it is not read.
    fn radii(&self, f: usize, line: &Line) -> [Option<f64>; 2] {
        let Some((surface, rims)) = self.faces.get(f) else { return [None; 2] };
        let edges = rims.iter().map(|r| self.rim_radii(r, line)).fold([0.0_f64, f64::INFINITY], |[most, least], [m, l]| [most.max(m), least.min(l)]);
        match *surface {
            FaceSurface::Plane { normal, point } => {
                let (n, p) = (arr(normal.vec()), arr(point));
                let square = dot(n, line.way);
                let least = if square.abs() > 1.0 - 1e-12 {
                    // (across the axis: nearest on an edge, unless the axis passes through the face)
                    let foot = vadd(line.at, vscale(line.way, dot(vsub(p, line.at), n) / square));
                    if self.holds(f, foot) { 0.0 } else { edges[1] }
                } else if square.abs() < 1e-12 {
                    // (the ends of a length of a ring lie in planes through the axis, but not on it)
                    let reach = |way: P3| rims.iter().map(|r| r.reach(way)).fold(f64::NEG_INFINITY, f64::max);
                    line.radii_in_plane(n, p, reach)[1]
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

/// A flat or round face of a part. It runs in straight lines from edge to edge, so all of it lies
/// between the points of its edges.
struct Patch {
    surface: FaceSurface,
    rim: Vec<P3>,
    /// The box of `rim`: its low corner and its high one.
    room: [P3; 2],
}

impl Patch {
    /// The faces of `part`: each flat or round one, and one that runs straight along one way in strips
    /// ([`Patch::strips`]); `None` where it has another or an edge is not read.
    fn all(part: &Body) -> Option<Vec<Self>> {
        let (edges, mut lines) = (part.edge_faces_and_points(), part.edge_polylines(FINE).ok()?);
        if edges.len() != lines.len() || lines.iter().any(Vec::is_empty) {
            return None;
        }
        // (a polyline is halved only where its middle lies off it: an S whose middle does not is one line there)
        for (e, line) in lines.iter_mut().enumerate() {
            if !matches!(part.edge_curve_kind(e), EdgeCurveKind::Line | EdgeCurveKind::Circle { .. }) {
                let run = [Run::of(part, e)?];
                *line = stations(&run, FINE)?.into_iter().map(|t| run[0].curve.point(t)).collect::<Option<_>>()?;
            }
        }
        let mut rims: Vec<Vec<P3>> = vec![Vec::new(); part.face_count()];
        for ((on, _), line) in edges.iter().zip(&lines) {
            for &f in on {
                rims.get_mut(f as usize)?.extend(line.iter().map(|&p| arr(p)));
            }
        }
        let mut all = Vec::with_capacity(rims.len());
        for (f, rim) in rims.into_iter().enumerate() {
            match face_surface(part, f) {
                Some(surface @ (FaceSurface::Plane { .. } | FaceSurface::Cylinder { .. })) if !rim.is_empty() => {
                    all.push(Self { surface, room: room_of(&rim), rim });
                }
                None => {
                    let own = (0..edges.len()).filter(|&e| edges[e].0.contains(&(f as u32)));
                    all.extend(Self::strips(part, f, &own.map(|e| lines[e].as_slice()).collect::<Vec<_>>())?);
                }
                Some(_) => return None,
            }
        }
        Some(all)
    }

    /// Face `f` of `part`, neither flat nor round, in flat strips from one point of its edges `own` (the points along each)
    /// to the next, where it is proved to run straight along a straight edge of it (a web's side along a curve); `None` for any other.
    fn strips(part: &Body, f: usize, own: &[&[Vec3]]) -> Option<Vec<Self>> {
        // (by its points, not its label: a swept wall's straight edge may be held as a spline. The proof is the kernel's)
        let mut ways = own.iter().filter_map(|line| if let [p, q] = **line { vunit(vsub(arr(q), arr(p))) } else { None });
        let way = ways.find(|&way| part.face_straying(f, way).ok().flatten().is_some_and(|by| by <= SLACK))?;
        let levels: Vec<f64> = own.iter().flat_map(|line| line.iter()).map(|&p| dot(arr(p), way)).collect();
        let (lo, hi) = (levels.iter().copied().fold(f64::INFINITY, f64::min), levels.iter().copied().fold(f64::NEG_INFINITY, f64::max));
        let at = |p: P3, level: f64| vadd(p, vscale(way, level - dot(p, way)));
        let strip = |two: &[Vec3]| {
            let (p, q) = (arr(two[0]), arr(two[1]));
            let normal = UnitVec3::new(vunit(cross(way, vsub(q, p)))?.into())?;
            let rim = vec![at(p, lo), at(p, hi), at(q, lo), at(q, hi)];
            Some(Self { surface: FaceSurface::Plane { normal, point: p.into() }, room: room_of(&rim), rim })
        };
        // (none from an edge along the way: the edges it ends on have that place)
        Some(own.iter().flat_map(|line| line.windows(2)).filter_map(strip).collect())
    }

    /// The way square to the face where `points` come nearest it.
    fn way(&self, points: &[P3], near: f64) -> Option<P3> {
        match self.surface {
            FaceSurface::Plane { normal, .. } => Some(arr(normal.vec())),
            FaceSurface::Cylinder { origin, axis, .. } => Line { at: arr(origin), way: arr(axis.vec()) }.towards(points, near),
            _ => None,
        }
    }

    /// Whether `points` lie within the cylinder the face is round (a bore's hollow), but for a dip of
    /// `slack` that leaves their `middle` within it.
    fn round_them(&self, points: &[P3], middle: P3, slack: f64) -> bool {
        let FaceSurface::Cylinder { origin, axis, radius } = self.surface else { return false };
        let line = Line { at: arr(origin), way: arr(axis.vec()) };
        line.off(middle) <= radius && points.iter().all(|&p| line.off(p) <= radius + slack)
    }
}

/// The box of `points`: its low corner and its high one.
fn room_of(points: &[P3]) -> [P3; 2] {
    points.iter().fold([[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]], |[lo, hi], p| {
        [std::array::from_fn(|k| lo[k].min(p[k])), std::array::from_fn(|k| hi[k].max(p[k]))]
    })
}

/// Whether no face of `faces` comes between `points`, but for a dip of `slack` that leaves their
/// `middle` clear: each face lies behind a plane they are all in front of, or is round them. What of
/// the space between the points is left by those planes and rounds bulges nowhere inwards, so it lies
/// all in the part or all out of it, as `middle` does.
fn off_faces(faces: &[Patch], points: &[P3], middle: P3, slack: f64) -> bool {
    let [lo, hi] = room_of(points);
    let near: Vec<&Patch> = faces.iter().filter(|f| (0..3).all(|k| f.room[0][k] - FINE <= hi[k] && f.room[1][k] + FINE >= lo[k])).collect();
    let ways: Vec<P3> = near.iter().filter_map(|f| f.way(points, 2.0 * slack)).flat_map(|w| [w, vscale(w, -1.0)]).collect();
    near.iter().all(|f| {
        f.round_them(points, middle, slack)
            || ways.iter().any(|&w| {
                let level = f.rim.iter().map(|&p| dot(p, w)).fold(f64::NEG_INFINITY, f64::max) + FINE;
                dot(middle, w) >= level && points.iter().all(|&p| dot(p, w) >= level - slack)
            })
    })
}

/// The planes and the round skins the whole of a part lies under, for a bead whose own faces are not
/// flat or round (a curved bead's are ruled between fitted curves): it is proved clear of the part cell
/// by cell, each cell with the whole part behind one plane (W205), or with no face of the part in it and
/// itself out of the part (W654: over a tube's rounded corner, in a hole or a cope).
pub(super) struct Under {
    planes: Vec<(P3, f64)>,
    rounds: Vec<(Line, f64)>,
    part: Body,
    /// Its faces, read the first time a cell has them on more than one side.
    faces: OnceLock<Option<Vec<Patch>>>,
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
        Some(Self { planes, rounds, part: part.clone(), faces: OnceLock::new() })
    }

    /// Whether a bead that lies in `cells` (each the corners of a piece of it) shares nothing with the
    /// part: each cell has the whole part behind one plane, a face's or one that touches its round skin,
    /// or is told out of it face by face ([`Under::outside`]).
    /// `slack`: how far (mm) a corner may read behind such a plane.
    pub(super) fn clear_of(&self, cells: &[Vec<Vec3>], slack: f64) -> bool {
        let left = cells.iter().filter(|cell| !self.out_of(cell, slack));
        let left: Vec<Vec<P3>> = left.map(|cell| cell.iter().map(|&p| arr(p)).collect()).collect();
        !cells.is_empty() && (left.is_empty() || self.outside(&left, slack))
    }

    /// Whether each of `cells` lies out of the part: no face of it comes into the cell, and the cell's
    /// middle is outside. The kernel is asked about one middle of each run of cells with no face
    /// between their middles (it takes a quarter of a millisecond a point).
    fn outside(&self, cells: &[Vec<P3>], slack: f64) -> bool {
        let Some(faces) = self.faces.get_or_init(|| Patch::all(&self.part)) else { return false };
        let mut asked: Vec<Vec3> = Vec::new();
        let mut last: Option<P3> = None;
        for cell in cells {
            let middle = vscale(cell.iter().fold([0.0; 3], |sum, &p| vadd(sum, p)), 1.0 / cell.len().max(1) as f64);
            if !off_faces(faces, cell, middle, slack) {
                return false;
            }
            if last.is_none_or(|from| !off_faces(faces, &[from, middle], vscale(vadd(from, middle), 0.5), 0.0)) {
                asked.push(middle.into());
            }
            last = Some(middle);
        }
        self.part.classify_points(&asked).is_ok_and(|classes| classes.iter().all(|class| *class == PointClass::Outside))
    }

    fn out_of(&self, cell: &[Vec3], slack: f64) -> bool {
        self.planes.iter().any(|(n, level)| cell.iter().all(|p| dot(arr(*p), *n) >= level - slack))
            || self.rounds.iter().any(|(line, radius)| {
                let cell: Vec<P3> = cell.iter().map(|p| arr(*p)).collect();
                // touching the skin under the cell's nearest corners
                line.towards(&cell, 2.0 * slack).is_some_and(|out| cell.iter().all(|&p| dot(line.across(p), out) >= radius - slack))
            })
    }
}

/// Whether `bead` is proved to share no volume with `part`; `false` where that is not proved.
pub(super) fn clear(bead: &Body, part: &Body) -> bool {
    let _span = solidcraft_profile::span("weld", "bead_clear");
    proved(bead, part).or_else(|| along_a_curve(bead, part)).unwrap_or(false)
}

/// The most points a curved edge is read at ([`stations`]).
const MOST_POINTS: usize = 4096;

/// What runs along a bead: an edge, or a row of the control points of a face's net (each with its weight).
enum Along {
    Edge(EdgeCurve),
    Row(CurveN<4>),
}

impl Along {
    fn interval(&self) -> [f64; 2] {
        match self {
            Self::Edge(curve) => curve.interval(),
            Self::Row(row) => [row.knots.first(), row.knots.last()].map(|t| t.copied().unwrap_or(f64::NAN)),
        }
    }

    fn point(&self, t: f64) -> Option<Vec3> {
        match self {
            Self::Edge(curve) => curve.point(t),
            Self::Row(row) => row.eval(t).map(|([x, y, z, w], _)| Vec3::new(x / w, y / w, z / w)),
        }
    }
}

/// A curved edge or a row: its curve, and the parameters where it goes over from one formula to the next.
struct Run {
    curve: Along,
    knots: Vec<f64>,
    /// How many even pieces [`Run::straight`] reads between two of its parameters.
    read: u32,
}

impl Run {
    fn of(body: &Body, edge: usize) -> Option<Self> {
        let exact = body.edge_exact(edge)?;
        Some(Self { curve: Along::Edge(body.edge_curve(edge)?), knots: knots(exact.parameters()), read: read_in(degree(exact.parameters())) })
    }

    /// The rows of face `f` of `body`, where its net runs along `sides` from the one to the other (a bead's convex or concave face): the
    /// face's points at a parameter lie within its rows' there, no weight being negative. `None` for any other face.
    fn rows(body: &Body, f: usize, sides: [&Self; 2]) -> Option<Vec<Self>> {
        let exact = body.face_exact(f)?;
        let Surface::RationalSpline { u_knots, v_knots, homogeneous } = exact.form.unwrap_or(exact.surface) else { return None };
        if !homogeneous.iter().flatten().all(|h| h[3] > 0.0) {
            return None;
        }
        // (the kernel turns a face over by exchanging its u and v: the joint may run along either)
        let turned = (0..homogeneous.first()?.len()).map(|j| homogeneous.iter().map(|at| at.get(j).copied()).collect());
        let turned = turned.collect::<Option<Vec<Vec<[f64; 4]>>>>()?;
        [(v_knots, homogeneous), (u_knots, turned)].into_iter().find_map(|(knots, net)| {
            let degree = knots.len().checked_sub(net.first()?.len() + 1)?;
            let row = |ctrl| Self { curve: Along::Row(CurveN { degree, knots: knots.clone(), ctrl }), knots: knots.clone(), read: read_in(degree) };
            let rows: Vec<Self> = net.into_iter().map(row).collect();
            let on = |row: &Self, side: &Self| {
                knots.windows(2).flat_map(|k| [k[0], 0.5 * (k[0] + k[1])]).all(|t| match (row.curve.point(t), side.curve.point(t)) {
                    (Some(p), Some(q)) => {
                        let by = vsub(arr(p), arr(q));
                        dot(by, by).sqrt() <= SLACK
                    }
                    _ => false,
                })
            };
            let ([a, b], first, last) = (sides, rows.first()?, rows.last()?);
            ((on(first, a) && on(last, b)) || (on(first, b) && on(last, a))).then_some(rows)
        })
    }

    /// Whether the edge runs along the line from its point at `a` to the one at `b`, by its points at even steps of the way
    /// ([`read_in`]), each within half of `off`: a cubic that is within that at a quarter, half and three quarters is within `off` all
    /// along (a row's too, whose weight hardly changes on the way).
    fn straight(&self, a: f64, b: f64, off: f64) -> Option<bool> {
        let at = |t: f64| self.curve.point(t).map(arr);
        let (p, q) = (at(a)?, at(b)?);
        for s in (1..self.read).map(|k| f64::from(k) / f64::from(self.read)) {
            let by = vsub(at(a + s * (b - a))?, vadd(p, vscale(vsub(q, p), s)));
            if !(dot(by, by).sqrt() <= 0.5 * off) {
                return Some(false);
            }
        }
        Some(true)
    }
}

/// The even pieces a curve of `degree` is read in, for its points between them to be within twice what these are off a line. For
/// `p` of degree n on [0, 1], at most M: `|p''|` is at most `4 n^2 (n^2 - 1) / 3 M` (Markov), so between places `h` apart `p` is
/// at most `h^2 / 8` of that over its value there, half of M where `h^2` is `3 / (n^2 (n^2 - 1))`.
fn read_in(degree: usize) -> u32 {
    if degree <= 3 {
        return 4;
    }
    let n = (degree * degree) as f64;
    (n * (n - 1.0) / 3.0).sqrt().ceil() as u32
}

/// The degree of `curve`'s formulas (a line's where it is none of a net's).
fn degree(curve: &RecordCurve) -> usize {
    match curve {
        RecordCurve::Spline { knots, points } => knots.len().saturating_sub(points.len() + 1),
        RecordCurve::RationalSpline { knots, homogeneous } => knots.len().saturating_sub(homogeneous.len() + 1),
        RecordCurve::SurfaceIntersection { leader, .. } => degree(leader),
        RecordCurve::Polyline { .. } | RecordCurve::Line { .. } | RecordCurve::Circle { .. } | RecordCurve::Ellipse { .. } => 1,
    }
}

/// The parameters at which `curve` goes over from one formula to the next.
fn knots(curve: &RecordCurve) -> Vec<f64> {
    match curve {
        RecordCurve::Spline { knots, .. } | RecordCurve::RationalSpline { knots, .. } => knots.clone(),
        RecordCurve::Polyline { points } => (0..points.len()).map(|k| k as f64).collect(),
        // (it runs on its leader's parameter)
        RecordCurve::SurfaceIntersection { leader, .. } => knots(leader),
        RecordCurve::Line { .. } | RecordCurve::Circle { .. } | RecordCurve::Ellipse { .. } => Vec::new(),
    }
}

/// The parameters between which each of `runs`, edges over one interval, runs straight to within `off` ([`Run::straight`]): their
/// ends, every knot, and halves between those as needed.
fn stations(runs: &[Run], off: f64) -> Option<Vec<f64>> {
    let [from, to] = runs.first()?.curve.interval();
    // (the nearest last)
    let mut ahead: Vec<f64> = runs.iter().flat_map(|run| &run.knots).copied().filter(|t| *t > from && *t < to).collect();
    ahead.push(to);
    ahead.sort_by(|a, b| b.total_cmp(a));
    ahead.dedup();
    let mut done = vec![from];
    while let (Some(&a), Some(&b)) = (done.last(), ahead.last()) {
        if done.len() + ahead.len() > MOST_POINTS {
            return None;
        }
        if runs.iter().map(|run| run.straight(a, b, off)).collect::<Option<Vec<_>>>()?.contains(&false) {
            ahead.push(0.5 * (a + b));
        } else {
            done.push(b);
            ahead.pop();
        }
    }
    Some(done)
}

/// [`proved`] for a fillet along one curved edge, square at both ends, against a part whose faces run straight one way (a web
/// along a curve): cell by cell, as a curved bead is ([`Under::clear_of`]). `None` for any other bead: the kernel's along one joint
/// has two flat ends of three edges and three edges from the one to the other, at one place along the joint for one parameter.
fn along_a_curve(bead: &Body, part: &Body) -> Option<bool> {
    let edges = bead.edge_faces_and_points();
    let sides = |f: usize| edges.iter().filter(|(on, _)| on.contains(&(f as u32))).count();
    let caps: Vec<u32> = (0..bead.face_count()).filter(|&f| sides(f) == 3 && bead.planar_face(f).is_some()).map(|f| f as u32).collect();
    let along: Vec<usize> = (0..edges.len()).filter(|&e| !edges[e].0.iter().any(|f| caps.contains(f))).collect();
    if (bead.face_count(), caps.len(), along.len()) != (5, 2, 3) {
        return None;
    }
    let mut runs: Vec<Run> = along.iter().map(|&e| Run::of(bead, e)).collect::<Option<_>>()?;
    // (a convex or concave side lies within its rows; a side that is not flat is asked below whether it runs straight across)
    let (across, mut round) = ([(0, 1), (1, 2), (2, 0)], Vec::new());
    for (i, j) in across {
        let f = *edges[along[i]].0.iter().find(|f| edges[along[j]].0.contains(f))? as usize;
        if let Some(rows) = Run::rows(bead, f, [&runs[i], &runs[j]]) {
            runs.extend(rows);
        } else if bead.planar_face(f).is_none() {
            round.push((i, j, f));
        }
    }
    let [from, to] = runs.first()?.curve.interval();
    if !runs.iter().map(|run| run.curve.interval()).all(|[a, b]| (a - from).abs().max((b - to).abs()) <= 1e-9 * (to - from)) {
        return None;
    }
    // the bead's three corners at `t`, and its rows' points
    let corners = |t: f64| runs.iter().map(|run| run.curve.point(t).map(arr)).collect::<Option<Vec<P3>>>();
    let long = |v: P3| dot(v, v).sqrt();
    let first = corners(from)?;
    let slack = slack(across.iter().map(|&(i, j)| long(vsub(first[j], first[i]))).fold(f64::INFINITY, f64::min));
    let read: Vec<Vec<P3>> = stations(&runs, 0.25 * slack)?.into_iter().map(corners).collect::<Option<_>>()?;
    // (straight from corner to corner: the side runs straight along the way from the one to the other, the same way at every station)
    let straight = |&(i, j, f): &(usize, usize, usize)| {
        let way = vunit(vsub(first[j], first[i]))?;
        let by = bead.face_straying(f, way).ok()??;
        let aside = |s: &Vec<P3>| long(cross(vsub(s[j], s[i]), way));
        Some(by <= SLACK && read.iter().all(|s| aside(s) <= slack))
    };
    if !round.iter().all(|side| straight(side) == Some(true)) {
        return None;
    }
    let cells: Vec<Vec<Vec3>> = read.windows(2).map(|two| two.iter().flatten().map(|&p| p.into()).collect()).collect();
    let under = Under { planes: Vec::new(), rounds: Vec::new(), part: part.clone(), faces: OnceLock::new() };
    // (with the bow under twice `slack` in all, which is still no hundredth of the bead)
    Some(under.clear_of(&cells, 1.5 * slack))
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
    // no face of the part in the bead: a point of the bead off the part says it is all outside. A point for each lump: what
    // the planes and rounds above leave can be in several pieces (beside a bar, between two planes nearer than it is thick),
    // and a lump in one of them says nothing of a lump in another
    let (lo, hi) = (arr(part_box.min), arr(part_box.max));
    let lumps = bead.lumps().ok()?;
    if lumps.len() <= 1 {
        return off_part(&middles_of(&own), part, lo, hi);
    }
    for lump in &lumps {
        if !off_part(&middles_of(&Skin::of(lump)?), part, lo, hi)? {
            return Some(false);
        }
    }
    Some(true)
}

/// A point in the middle of each edge of `skin`.
fn middles_of(skin: &Skin) -> Vec<P3> {
    skin.faces
        .iter()
        .flat_map(|(_, rims)| rims)
        .filter_map(|r| match r.points.as_slice() {
            [p, q] => Some(vscale(vadd(*p, *q), 0.5)),
            points => points.get(points.len() / 2).copied(),
        })
        .collect()
}

/// Whether the lump of the points `middles` lies off `part`, whose box is `lo` to `hi`, no face of it being in the lump: as the
/// first of them says that is not on the part's skin. `None` where all are.
fn off_part(middles: &[P3], part: &Body, lo: P3, hi: P3) -> Option<bool> {
    if middles.iter().any(|p| (0..3).any(|k| p[k] < lo[k] - SLACK || p[k] > hi[k] + SLACK)) {
        return Some(true);
    }
    middles.iter().find_map(|&p| match part.classify_point(p.into()) {
        Ok(PointClass::Outside) => Some(true),
        Ok(PointClass::OnBoundary) => None,
        Ok(PointClass::Inside) | Err(_) => Some(false),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_kernel::BoolOp;

    /// `1000 t (t - 1/4) (t - 1/2) (t - 3/4) (t - 1)` is 0 at every quarter and 3.2 at an eighth: no straight run. As
    /// control points of degree 5: `b_i` is the sum over `j` of `C(i, j) / C(5, j)` times the power's `a_j`.
    #[test]
    fn a_curve_that_crosses_its_chord_at_every_quarter_is_not_straight() {
        let powers = [0.0, 93.75, -781.25, 2187.5, -2500.0, 1000.0];
        let choose = |n: usize, k: usize| (0..k).fold(1.0, |c, i| c * (n as f64 - i as f64) / (i as f64 + 1.0));
        let at = |i: usize| (0..=i).map(|j| choose(i, j) / choose(5, j) * powers[j]).sum::<f64>();
        let row = |high: f64| {
            let ctrl = (0..=5).map(|i| [i as f64 / 5.0, high * at(i), 0.0, 1.0]).collect();
            let knots = [vec![0.0; 6], vec![1.0; 6]].concat();
            Run { curve: Along::Row(CurveN { degree: 5, knots: knots.clone(), ctrl }), knots, read: read_in(5) }
        };
        assert_eq!(row(1.0).straight(0.0, 1.0, 0.01), Some(false));
        assert_eq!(row(0.0).straight(0.0, 1.0, 0.01), Some(true));
        assert_eq!((read_in(3), read_in(5)), (4, 15));
    }

    /// A tube of `outer` and `inner` radius, round the Z axis, from z -5 to 25.
    fn tube(outer: f64, inner: f64) -> Body {
        let up: Vec3 = [0.0, 0.0, 1.0].into();
        let out = solidcraft_kernel::cylinder([0.0, 0.0, -5.0].into(), up, outer, 30.0).unwrap();
        let bore = solidcraft_kernel::cylinder([0.0, 0.0, -6.0].into(), up, inner, 32.0).unwrap();
        solidcraft_kernel::boolean(&out, &bore, BoolOp::Cut).unwrap().unwrap()
    }

    /// A quarter of a ring round the Z axis, from radius `inner` to `outer` and from z 0 to 4. Its ends lie in the planes
    /// x = 0 and y = 0, which pass through the axis.
    fn quarter_ring(inner: f64, outer: f64) -> Body {
        let up: Vec3 = [0.0, 0.0, 1.0].into();
        let out = solidcraft_kernel::cylinder([0.0, 0.0, -1.0].into(), up, outer, 6.0).unwrap();
        let bore = solidcraft_kernel::cylinder([0.0, 0.0, -2.0].into(), up, inner, 8.0).unwrap();
        let ring = solidcraft_kernel::boolean(&out, &bore, BoolOp::Cut).unwrap().unwrap();
        let quarter = solidcraft_kernel::box_solid([0.0, 0.0, 0.0].into(), [outer + 1.0, outer + 1.0, 4.0].into()).unwrap();
        solidcraft_kernel::boolean(&ring, &quarter, BoolOp::Intersect).unwrap().unwrap()
    }

    /// A length of a ring is told clear of the tube it lies on, though its two ends lie in planes through the tube's axis: the
    /// ends themselves come no nearer to it than the tube's skin. One 0.05 mm into the wall is not, and one in the bore is.
    #[test]
    fn a_piece_of_a_ring_is_clear_of_the_tube_beside_it_w215() {
        let thick = tube(10.0, 8.0);
        assert!(clear(&quarter_ring(10.0, 12.0), &thick), "on the skin");
        assert!(clear(&quarter_ring(10.05, 12.0), &thick), "0.05 mm off it");
        assert!(!clear(&quarter_ring(9.95, 12.0), &thick), "0.05 mm into the wall");
        assert!(clear(&quarter_ring(1.0, 5.0), &tube(10.0, 9.5)), "in the bore");
    }

    /// A bead of two lengths, one on each side of a 30 mm bar and narrower than it, and a block that holds the one on +y whole, with
    /// no face within 2 mm of it: no face of the block comes into the room beside the bar that the bead lies in. That room is in
    /// two pieces, so the other length, off the block, must not answer for both.
    #[test]
    fn a_bead_of_two_lumps_one_of_them_inside_the_part_is_not_clear_w215() {
        let up: Vec3 = [0.0, 0.0, 1.0].into();
        let outer = solidcraft_kernel::cylinder([0.0, 0.0, -1.0].into(), up, 19.0, 5.0).unwrap();
        let bore = solidcraft_kernel::cylinder([0.0, 0.0, -2.0].into(), up, 15.05, 7.0).unwrap();
        let ring = solidcraft_kernel::boolean(&outer, &bore, BoolOp::Cut).unwrap().unwrap();
        let piece = |y_lo: f64, y_hi: f64| {
            let window = solidcraft_kernel::box_solid([-2.7, y_lo, 0.0].into(), [2.7, y_hi, 4.0].into()).unwrap();
            solidcraft_kernel::boolean(&ring, &window, BoolOp::Intersect).unwrap().unwrap()
        };
        let bead = solidcraft_kernel::boolean(&piece(0.0, 20.0), &piece(-20.0, 0.0), BoolOp::Union).unwrap().unwrap();
        assert_eq!(bead.lumps().unwrap().len(), 2, "two lumps");
        let block = solidcraft_kernel::box_solid([-4.0, 13.0, -2.0].into(), [4.0, 21.0, 8.0].into()).unwrap();
        assert!(!clear(&bead, &block), "a lump inside the block is not clear");
    }
}
