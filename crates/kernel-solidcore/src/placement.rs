//! A record moved by a rigid motion: a rotation and a translation. Every point, axis and control
//! point moves; every parameter, pcurve, tolerance, orientation and the canonical order stay as
//! they are, because a rigid motion keeps distances, angles and handedness. The moved record is
//! the same B-rep in other coordinates, exactly. A scaling or shear ([`mapped`]) keeps a record
//! of planes, splines, lines and conics the same way (a circle becomes an ellipse), its
//! tolerances grown; it changes the kinds or
//! parameters of the other geometry: that is a kernel operation, not this. A reflection
//! ([`reflected`]) keeps a record of planes, splines, lines and conics with its parameters too,
//! each face used from its other side and the edges numbered again; of other geometry it is
//! the kernel's as well.
use cad_geom::det::DetMath;
use solidcore_record::brep::blend::{
    BlendDefinition, BlendDefinitionRecord, NurbsCurveRecord, NurbsSurfaceRecord, PlaneSupportRecord, ProceduralBlendRecord, RevolutionRecord,
    SupportRecord,
};
use solidcore_record::brep::sweep::{SweepDefinition, SweepMotion};
use solidcore_record::brep::{Brep, Curve, Frame, Surface};

/// A rotation (rows of an orthonormal matrix with determinant +1) and a translation:
/// `p ↦ rotation · p + translation`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rigid {
    pub rotation: [[f64; 3]; 3],
    pub translation: [f64; 3],
}

/// How far the rotation may be from orthonormal (per entry of RᵀR − I) and its determinant from 1.
const ORTHONORMAL: f64 = 1e-9;

impl Rigid {
    /// No motion.
    const STILL: Rigid = Rigid { rotation: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], translation: [0.0; 3] };

    /// The rigid motion of a column-major affine matrix (columns 0–2 the images of x, y and z,
    /// column 3 the translation), or `None` when its linear part scales, shears or reflects.
    pub fn of_matrix(m: &[[f64; 4]; 4]) -> Option<Rigid> {
        if m.iter().flatten().any(|x| !x.is_finite()) || m[0][3] != 0.0 || m[1][3] != 0.0 || m[2][3] != 0.0 || m[3][3] != 1.0 {
            return None;
        }
        let rotation = [[m[0][0], m[1][0], m[2][0]], [m[0][1], m[1][1], m[2][1]], [m[0][2], m[1][2], m[2][2]]];
        let column = |j: usize| [rotation[0][j], rotation[1][j], rotation[2][j]];
        let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        for i in 0..3 {
            for j in 0..3 {
                let want = if i == j { 1.0 } else { 0.0 };
                if (dot(column(i), column(j)) - want).abs() > ORTHONORMAL {
                    return None;
                }
            }
        }
        let [a, b, c] = rotation;
        let det = a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0]) + a[2] * (b[0] * c[1] - b[1] * c[0]);
        ((det - 1.0).abs() <= ORTHONORMAL).then_some(Rigid { rotation, translation: [m[3][0], m[3][1], m[3][2]] })
    }

    pub(crate) fn direction(&self, d: [f64; 3]) -> [f64; 3] {
        self.rotation.map(|row| row[0] * d[0] + row[1] * d[1] + row[2] * d[2])
    }

    pub(crate) fn point(&self, p: [f64; 3]) -> [f64; 3] {
        let r = self.direction(p);
        [r[0] + self.translation[0], r[1] + self.translation[1], r[2] + self.translation[2]]
    }

    /// Whether the rotation part is a signed permutation of the coordinate axes (pure translation
    /// or 90°/180°/270° turns about coordinate axes), so transforming an exact AABB yields the
    /// exact AABB of the moved body with no rotational expansion.
    pub(crate) fn is_axis_aligned(&self) -> bool {
        const TOL: f64 = 1e-15;
        let mut col_used = [false; 3];
        for row in self.rotation {
            let mut pivot = None;
            for (j, v) in row.iter().enumerate() {
                if (v.abs() - 1.0).abs() <= TOL {
                    if pivot.is_some() || col_used[j] {
                        return false;
                    }
                    pivot = Some(j);
                } else if v.abs() > TOL {
                    return false;
                }
            }
            let Some(j) = pivot else { return false };
            col_used[j] = true;
        }
        true
    }

    /// The tight AABB of `bb` moved by this rigid motion (Arvo's method): exact when
    /// [`Self::is_axis_aligned`], and a conservative enclosing AABB for arbitrary rotations.
    pub(crate) fn transform_aabb(&self, bb: solidcraft_geom::Aabb3) -> Option<solidcraft_geom::Aabb3> {
        let lo = [bb.min.x, bb.min.y, bb.min.z];
        let hi = [bb.max.x, bb.max.y, bb.max.z];
        if bb.is_empty() || !lo.into_iter().chain(hi).all(f64::is_finite) {
            return None;
        }
        let mut out_min = self.translation;
        let mut out_max = self.translation;
        for i in 0..3 {
            for j in 0..3 {
                let a = self.rotation[i][j] * lo[j];
                let b = self.rotation[i][j] * hi[j];
                out_min[i] += a.min(b);
                out_max[i] += a.max(b);
            }
        }
        if !out_min.into_iter().chain(out_max).all(f64::is_finite) {
            return None;
        }
        Some(solidcraft_geom::Aabb3 {
            min: solidcore_record::Vec3::new(out_min[0], out_min[1], out_min[2]),
            max: solidcore_record::Vec3::new(out_max[0], out_max[1], out_max[2]),
        })
    }

    /// A homogeneous control point `[x w, y w, z w, w]`: the point moves, its weight stays.
    fn homogeneous(&self, h: [f64; 4]) -> [f64; 4] {
        let r = self.direction([h[0], h[1], h[2]]);
        let w = h[3];
        [r[0] + w * self.translation[0], r[1] + w * self.translation[1], r[2] + w * self.translation[2], w]
    }

    /// The column-major affine matrix of this motion.
    fn matrix(&self) -> [[f64; 4]; 4] {
        let (r, t) = (self.rotation, self.translation);
        [[r[0][0], r[1][0], r[2][0], 0.0], [r[0][1], r[1][1], r[2][1], 0.0], [r[0][2], r[1][2], r[2][2], 0.0], [t[0], t[1], t[2], 1.0]]
    }

    fn frame(&self, f: &Frame) -> Option<Frame> {
        let [x_axis, y_axis] = solidcore_ops::affine::orthonormal_axes(self.direction(f.x_axis), self.direction(f.y_axis)).ok()?;
        Some(Frame { origin: self.point(f.origin), x_axis, y_axis })
    }

    /// The curve moved; `None` for one on a blend by its definition ([`moved`]).
    pub(crate) fn curve(&self, c: &Curve) -> Option<Curve> {
        Some(match c {
            Curve::Line { start, end } => Curve::Line { start: self.point(*start), end: self.point(*end) },
            Curve::Circle { frame, radius } => Curve::Circle { frame: self.frame(frame)?, radius: *radius },
            Curve::Ellipse { frame, radii } => Curve::Ellipse { frame: self.frame(frame)?, radii: *radii },
            Curve::Polyline { points } => Curve::Polyline { points: points.iter().map(|p| self.point(*p)).collect() },
            Curve::Spline { knots, points } => Curve::Spline { knots: knots.clone(), points: points.iter().map(|p| self.point(*p)).collect() },
            Curve::RationalSpline { knots, homogeneous } => {
                Curve::RationalSpline { knots: knots.clone(), homogeneous: homogeneous.iter().map(|h| self.homogeneous(*h)).collect() }
            }
            Curve::SurfaceIntersection { surfaces, leader, tolerance } => Curve::SurfaceIntersection {
                surfaces: [Box::new(self.surface(&surfaces[0])?), Box::new(self.surface(&surfaces[1])?)],
                leader: Box::new(self.curve(leader)?),
                tolerance: *tolerance,
            },
        })
    }

    /// The surface moved; `None` for a blend by its definition, which the kernel moves with its
    /// net ([`moved`]).
    pub(crate) fn surface(&self, s: &Surface) -> Option<Surface> {
        Some(match s {
            Surface::Plane { origin, u_axis, v_axis } => {
                let [u_axis, v_axis] = solidcore_ops::affine::rigid_plane_axes(&self.matrix(), *u_axis, *v_axis).ok()?;
                Surface::Plane { origin: self.point(*origin), u_axis, v_axis }
            }
            Surface::PlaneThrough { origin, u_point, v_point } => {
                let (origin, [u_axis, v_axis]) = solidcore_ops::affine::rigid_plane_through(&self.matrix(), *origin, *u_point, *v_point).ok()?;
                Surface::Plane { origin, u_axis, v_axis }
            }
            Surface::Cylinder { frame, radius } => Surface::Cylinder { frame: self.frame(frame)?, radius: *radius },
            Surface::Cone { frame, radius_at_origin, half_angle } => {
                Surface::Cone { frame: self.frame(frame)?, radius_at_origin: *radius_at_origin, half_angle: *half_angle }
            }
            Surface::Sphere { frame, radius } => Surface::Sphere { frame: self.frame(frame)?, radius: *radius },
            Surface::BallPatch { center, radius } => Surface::BallPatch { center: self.point(*center), radius: *radius },
            Surface::Torus { frame, major_radius, minor_radius, tube_start } => {
                Surface::Torus { frame: self.frame(frame)?, major_radius: *major_radius, minor_radius: *minor_radius, tube_start: *tube_start }
            }
            Surface::Spline { u_knots, v_knots, points } => Surface::Spline {
                u_knots: u_knots.clone(),
                v_knots: v_knots.clone(),
                points: points.iter().map(|row| row.iter().map(|p| self.point(*p)).collect()).collect(),
            },
            Surface::RationalSpline { u_knots, v_knots, homogeneous } => Surface::RationalSpline {
                u_knots: u_knots.clone(),
                v_knots: v_knots.clone(),
                homogeneous: solidcore_ops::affine::moved_net(u_knots, v_knots, homogeneous, |h| self.homogeneous(h)).ok()?,
            },
            // The revolution's own placement is composed with the motion; profile and axis stay
            // where the producer put them.
            Surface::PlacedRevolution { profile, origin, axis, matrix, forward } => Surface::PlacedRevolution {
                profile: profile.clone(),
                origin: *origin,
                axis: *axis,
                matrix: compose(&self.matrix(), matrix),
                forward: *forward,
            },
            // The definition moves as the kernel moves it: its supports, leader and centre. A
            // procedural blend's bound takes in the motion's rounding, from its net ([`moved`]).
            Surface::Blend { definition } => Surface::Blend { definition: Box::new(self.blend(definition)?) },
            // A screw sweep moves exactly with a proper rigid motion: its profile, axis, law
            // direction and offset source move. The pitch, stations and map stay.
            Surface::Sweep { definition } => Surface::Sweep { definition: Box::new(self.sweep(definition)?) },
        })
    }

    /// A screw sweep's definition moved. `None` for a motion only near rigid, as for a blend.
    fn sweep(&self, d: &SweepDefinition) -> Option<SweepDefinition> {
        if !self.exact() {
            return None;
        }
        let mut d = d.clone();
        d.profile = self.curve(&d.profile)?;
        if let Some(offset) = &mut d.normal_offset {
            offset.points = offset.points.map(|point| self.point(point));
        }
        let SweepMotion::Screw { origin, axis, law, .. } = &mut d.motion;
        *origin = self.point(*origin);
        *axis = self.direction(*axis);
        if let Some(law) = law {
            law.direction = self.direction(law.direction);
        }
        Some(d)
    }

    /// Whether the rotation is orthonormal to rounding: a motion [`moved`] moves blend
    /// definitions by (beyond that it leaves them to the kernel). Faces that are not blends by
    /// their definition move by any rigid motion.
    pub fn is_exact(&self) -> bool {
        self.exact()
    }

    /// Whether this motion moves by at most [`NEAR`] and its rotation's entries are at most 1.5,
    /// so it takes no record that is [`near_origin`] past the ceiling.
    pub fn is_short(&self) -> bool {
        near(self.translation) && self.rotation.iter().flatten().all(|r| r.abs() <= 1.5)
    }

    fn stored_point_fits(&self, p: [f64; 3]) -> bool {
        fits_point(self.point(p))
    }

    /// Homogeneous controls as stored, `R·(xw, yw, zw) + w·t`, weight unchanged. The stored
    /// components, not the cartesian point: a weight above 1 can fail while the point does not.
    fn stored_homogeneous_fits(&self, h: [f64; 4]) -> bool {
        let [x, y, z, _] = self.homogeneous(h);
        fits(x) && fits(y) && fits(z)
    }

    /// Frame origin after the motion. Re-unitized axes stay unit, so they cannot newly fail the
    /// ceiling; [`Self::frame`] returning `None` is not a ceiling failure.
    fn frame_origin_fits(&self, frame: &Frame) -> bool {
        self.frame(frame).is_none_or(|frame| fits_point(frame.origin))
    }

    fn plane_fits(&self, origin: [f64; 3], u_axis: [f64; 3], v_axis: [f64; 3]) -> bool {
        let Ok([u_axis, v_axis]) = solidcore_ops::affine::rigid_plane_axes(&self.matrix(), u_axis, v_axis) else {
            return true;
        };
        self.stored_point_fits(origin) && u_axis.into_iter().chain(v_axis).all(fits)
    }

    fn plane_through_fits(&self, origin: [f64; 3], u_point: [f64; 3], v_point: [f64; 3]) -> bool {
        let Ok((origin, [u_axis, v_axis])) = solidcore_ops::affine::rigid_plane_through(&self.matrix(), origin, u_point, v_point) else {
            return true;
        };
        fits_point(origin) && u_axis.into_iter().chain(v_axis).all(fits)
    }

    /// The revolution's placement after this motion: the matrix entries `validate_built` reads.
    /// Profile, origin and axis are not moved.
    fn placement_fits(&self, matrix: &[[f64; 4]; 4]) -> bool {
        compose(&self.matrix(), matrix).into_iter().flatten().all(fits)
    }

    /// Numbers [`Self::curve`] stores that the record's `numbers` check sees. Knots, weights,
    /// radii and tolerances are unchanged.
    fn curve_fits(&self, c: &Curve) -> bool {
        match c {
            Curve::Line { start, end } => self.stored_point_fits(*start) && self.stored_point_fits(*end),
            Curve::Circle { frame, .. } | Curve::Ellipse { frame, .. } => self.frame_origin_fits(frame),
            Curve::Polyline { points } => points.iter().all(|p| self.stored_point_fits(*p)),
            Curve::Spline { points, .. } => points.iter().all(|p| self.stored_point_fits(*p)),
            Curve::RationalSpline { homogeneous, .. } => homogeneous.iter().all(|h| self.stored_homogeneous_fits(*h)),
            Curve::SurfaceIntersection { surfaces, leader, .. } => {
                self.surface_fits(&surfaces[0]) && self.surface_fits(&surfaces[1]) && self.curve_fits(leader)
            }
        }
    }

    /// Numbers [`Self::surface`] stores that the record's `numbers` check sees. A blend
    /// definition is finite-only, so its net is not under that ceiling.
    fn surface_fits(&self, s: &Surface) -> bool {
        match s {
            Surface::Plane { origin, u_axis, v_axis } => self.plane_fits(*origin, *u_axis, *v_axis),
            Surface::PlaneThrough { origin, u_point, v_point } => self.plane_through_fits(*origin, *u_point, *v_point),
            Surface::Cylinder { frame, .. } | Surface::Cone { frame, .. } | Surface::Sphere { frame, .. } | Surface::Torus { frame, .. } => {
                self.frame_origin_fits(frame)
            }
            Surface::BallPatch { center, .. } => self.stored_point_fits(*center),
            Surface::Spline { points, .. } => points.iter().flatten().all(|p| self.stored_point_fits(*p)),
            // (a net that is no surface is not stored: [`Self::surface`] gives `None`)
            Surface::RationalSpline { u_knots, v_knots, homogeneous } => {
                solidcore_ops::affine::moved_net(u_knots, v_knots, homogeneous, |h| self.homogeneous(h))
                    .map_or(true, |net| net.iter().flatten().all(|[x, y, z, _]| fits(*x) && fits(*y) && fits(*z)))
            }
            Surface::PlacedRevolution { matrix, .. } => self.placement_fits(matrix),
            Surface::Blend { .. } => true,
            Surface::Sweep { definition } => {
                let SweepMotion::Screw { origin, .. } = &definition.motion;
                self.curve_fits(&definition.profile)
                    && self.stored_point_fits(*origin)
                    && definition.normal_offset.is_none_or(|offset| offset.points.into_iter().all(|point| self.stored_point_fits(point)))
            }
        }
    }

    fn exact(&self) -> bool {
        const ROUNDING: f64 = 16.0 * f64::EPSILON;
        let column = |j: usize| [self.rotation[0][j], self.rotation[1][j], self.rotation[2][j]];
        (0..3).all(|i| (0..3).all(|j| (dot(column(i), column(j)) - if i == j { 1.0 } else { 0.0 }).abs() <= ROUNDING))
    }

    /// A blend's definition moved: the supports, the leader and (an exact round's) the centre
    /// the class is read at. Seeds are on the supports' parameters, the radius law on the
    /// leader's, and offsets and sides along the normals, which move with the supports. `None`
    /// for a motion only near rigid or a definition of a form this does not know to move.
    fn blend(&self, d: &BlendDefinition) -> Option<BlendDefinition> {
        if !self.exact() {
            return None;
        }
        Some(match d {
            BlendDefinition::Procedural(r) => BlendDefinition::Procedural(Box::new(self.procedural(r)?)),
            // An offset's base moves with its net; the distance along the base's normal and the
            // map of parameters stay. Its bound is proved again for the moved numbers ([`moved`]).
            BlendDefinition::Offset(o) => {
                let mut o = o.clone();
                o.base = self.nurbs_surface(&o.base)?;
                BlendDefinition::Offset(o)
            }
            // A definition the record does not move: the body is moved by the kernel instead.
            BlendDefinition::BlendOffset(_) => return None,
            BlendDefinition::ExactRound(r) => {
                let mut r = r.clone();
                r.supports = [self.support(&r.supports[0])?, self.support(&r.supports[1])?];
                r.leader = match &r.leader {
                    Some(leader) => Some(self.nurbs_curve(leader)?),
                    None => None,
                };
                r.inputs.centre = self.point(r.inputs.centre);
                BlendDefinition::ExactRound(r)
            }
        })
    }

    /// A procedural definition moved, its bound as it was ([`widened`] takes in the rounding).
    fn procedural(&self, d: &BlendDefinitionRecord) -> Option<BlendDefinitionRecord> {
        let mut d = d.clone();
        d.supports = [self.support(&d.supports[0])?, self.support(&d.supports[1])?];
        d.leader = self.nurbs_curve(&d.leader)?;
        Some(d)
    }

    /// The cone or cylinder moved. `None` when the moved axes are not a frame: the support
    /// then keeps no revolution and reopens from its label.
    fn revolution(&self, r: &RevolutionRecord) -> Option<RevolutionRecord> {
        let [x_axis, y_axis] = solidcore_ops::affine::orthonormal_axes(self.direction(r.x_axis), self.direction(r.y_axis)).ok()?;
        Some(RevolutionRecord { origin: self.point(r.origin), x_axis, y_axis, radius: r.radius, semi_angle_deg: r.semi_angle_deg })
    }

    /// The plane moved. `None` when the moved axes are not a frame: the support then keeps
    /// no stored plane and reopens from its label.
    fn plane(&self, p: &PlaneSupportRecord) -> Option<PlaneSupportRecord> {
        let moved_x = self.direction(p.x_axis);
        let moved_y = self.direction(p.y_axis);
        let x_len = dot(moved_x, moved_x).sqrt();
        let y_len = dot(moved_y, moved_y).sqrt();
        let [x_axis, y_axis] = solidcore_ops::affine::orthonormal_axes(moved_x, moved_y).ok()?;
        let uv_scale = [p.uv_scale[0] * x_len, p.uv_scale[1] * y_len];
        if !uv_scale.iter().all(|s| s.is_finite() && *s != 0.0) {
            return None;
        }
        Some(PlaneSupportRecord { origin: self.point(p.origin), x_axis, y_axis, uv_scale })
    }

    pub(crate) fn support(&self, s: &SupportRecord) -> Option<SupportRecord> {
        Some(match s {
            SupportRecord::Nurbs { kind, form, revolution, plane } => SupportRecord::Nurbs {
                kind: *kind,
                form: self.nurbs_surface(form)?,
                revolution: revolution.as_ref().and_then(|r| self.revolution(r)),
                plane: plane.as_ref().and_then(|p| self.plane(p)),
            },
            SupportRecord::Blend(b) => {
                let net = self.nurbs_surface(&b.net)?;
                let mut definition = self.procedural(&b.definition)?;
                definition.bound = widened(definition.bound, net_points(&net)?);
                SupportRecord::Blend(Box::new(ProceduralBlendRecord { definition, net }))
            }
        })
    }

    /// A control point as stored, `(w x, w y, w z)` with weight `w`, or `(x, y, z)`.
    fn stored(&self, p: [f64; 3], w: Option<f64>) -> [f64; 3] {
        match w {
            Some(w) => {
                let h = self.homogeneous([p[0], p[1], p[2], w]);
                [h[0], h[1], h[2]]
            }
            None => self.point(p),
        }
    }

    pub(crate) fn nurbs_surface(&self, f: &NurbsSurfaceRecord) -> Option<NurbsSurfaceRecord> {
        let weights = weights_of(f.weights.as_deref(), f.points.len())?;
        Some(NurbsSurfaceRecord { points: f.points.iter().enumerate().map(|(i, p)| self.stored(*p, weights(i))).collect(), ..f.clone() })
    }

    /// A curve in space (the leader); `None` for a planar one, which is in some other frame.
    fn nurbs_curve(&self, c: &NurbsCurveRecord) -> Option<NurbsCurveRecord> {
        if c.dim != 3 || !c.points_3d {
            return None;
        }
        let weights = weights_of(c.weights.as_deref(), c.points.len())?;
        Some(NurbsCurveRecord { points: c.points.iter().enumerate().map(|(i, p)| self.stored(*p, weights(i))).collect(), ..c.clone() })
    }
}

/// The weight of each of `count` control points, when there are weights; `None` when their
/// number is not the points'.
fn weights_of(weights: Option<&[f64]>, count: usize) -> Option<impl Fn(usize) -> Option<f64> + '_> {
    if weights.is_some_and(|w| w.len() != count) {
        return None;
    }
    Some(move |i: usize| weights.and_then(|w| w.get(i).copied()))
}

/// The points and weights of a net's control points (stored weighted when rational).
fn net_points(net: &NurbsSurfaceRecord) -> Option<Vec<([f64; 3], f64)>> {
    let weights = weights_of(net.weights.as_deref(), net.points.len())?;
    net.points
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let w = weights(i).unwrap_or(1.0);
            (w > 0.0 && w.is_finite()).then(|| (p.map(|x| x / w), w))
        })
        .collect()
}

/// A procedural blend's bound after a rigid motion of its net, as the kernel widens it (its
/// `transform_rounding`): each homogeneous coordinate is three products, their sum and the
/// weighted translation (six operations) on coordinates of at most the moved net's size, divided
/// by the least weight.
fn widened(bound: f64, net: Vec<([f64; 3], f64)>) -> f64 {
    let size = net.iter().fold(0.0_f64, |a, (p, _)| a.max(dot(*p, *p).sqrt()));
    let (lo, hi) = net.iter().fold((f64::INFINITY, 0.0_f64), |(lo, hi), (_, w)| (lo.min(*w), hi.max(*w)));
    let nu = 6.0 * (f64::EPSILON / 2.0);
    bound + nu / (1.0 - nu) * (hi / lo) * size
}

/// The net of a face's NURBS form (its `nurbs`), as a definition's net is stored.
fn face_net(s: &Surface) -> Option<Vec<([f64; 3], f64)>> {
    match s {
        Surface::Spline { points, .. } => Some(points.iter().flatten().map(|p| (*p, 1.0)).collect()),
        Surface::RationalSpline { homogeneous, .. } => {
            homogeneous.iter().flatten().map(|h| (h[3] > 0.0 && h[3].is_finite()).then(|| ([h[0] / h[3], h[1] / h[3], h[2] / h[3]], h[3]))).collect()
        }
        _ => None,
    }
}

/// The ceiling `Brep::validate_built` applies to a stored coordinate: finite, absolute value at
/// most 1e12.
const COORDINATE_CEILING: f64 = 1e12;

fn fits(x: f64) -> bool {
    x.is_finite() && x.abs() <= COORDINATE_CEILING
}

fn fits_point(p: [f64; 3]) -> bool {
    p.into_iter().all(fits)
}

/// Whether every coordinate [`moved`] would store, that the record's `numbers` check sees, is
/// finite and at most 1e12 in absolute value. Does not clone the record. A move helper returning
/// `None` is not a failure here: [`moved`] does not store that record. Unchanged fields (knots,
/// weights, radii, angles, intervals) are not read again. A blend definition's net is not under
/// this ceiling; the blend face's own NURBS form is.
pub fn within_coordinate_ceiling(brep: &Brep, motion: &Rigid) -> bool {
    brep.vertices.iter().all(|v| motion.stored_point_fits(v.point))
        && brep.edges.iter().all(|e| motion.curve_fits(&e.curve) && e.nurbs.as_ref().is_none_or(|n| motion.curve_fits(n)))
        && brep.faces.iter().all(|f| motion.surface_fits(&f.surface) && f.nurbs.as_ref().is_none_or(|n| motion.surface_fits(n)))
}

/// A coordinate up to which [`near_origin`] and [`Rigid::is_short`] hold, far below
/// [`COORDINATE_CEILING`].
const NEAR: f64 = 1e8;

/// A homogeneous control point's weight up to which [`near_origin`] holds.
const NEAR_WEIGHT: f64 = 1e3;

fn near(p: [f64; 3]) -> bool {
    p.into_iter().all(|x| x.abs() <= NEAR)
}

fn near_homogeneous(h: [f64; 4]) -> bool {
    near([h[0], h[1], h[2]]) && h[3].abs() <= NEAR_WEIGHT
}

/// Whether every number of `brep` that [`within_coordinate_ceiling`] moves is so small that no
/// motion with [`Rigid::is_short`] can take it past the ceiling: what is stored is at most
/// `3 * 1.5 * NEAR + NEAR_WEIGHT * NEAR` for a control point, and less for every other form. It
/// does not depend on the motion, so a part dragged through a design is walked once, not at every
/// step (#35177).
pub fn near_origin(brep: &Brep) -> bool {
    brep.vertices.iter().all(|v| near(v.point))
        && brep.edges.iter().all(|e| curve_near(&e.curve) && e.nurbs.as_ref().is_none_or(|n| curve_near(n)))
        && brep.faces.iter().all(|f| surface_near(&f.surface) && f.nurbs.as_ref().is_none_or(|n| surface_near(n)))
}

/// [`Rigid::curve_fits`]'s numbers, before the motion.
fn curve_near(c: &Curve) -> bool {
    match c {
        Curve::Line { start, end } => near(*start) && near(*end),
        Curve::Circle { frame, .. } | Curve::Ellipse { frame, .. } => near(frame.origin),
        Curve::Polyline { points } | Curve::Spline { points, .. } => points.iter().all(|p| near(*p)),
        Curve::RationalSpline { homogeneous, .. } => homogeneous.iter().all(|h| near_homogeneous(*h)),
        Curve::SurfaceIntersection { surfaces, leader, .. } => surfaces.iter().all(|s| surface_near(s)) && curve_near(leader),
    }
}

/// [`Rigid::surface_fits`]'s numbers, before the motion.
fn surface_near(s: &Surface) -> bool {
    match s {
        Surface::Plane { origin, u_axis, v_axis } => near(*origin) && near(*u_axis) && near(*v_axis),
        Surface::PlaneThrough { origin, u_point, v_point } => near(*origin) && near(*u_point) && near(*v_point),
        Surface::Cylinder { frame, .. } | Surface::Cone { frame, .. } | Surface::Sphere { frame, .. } | Surface::Torus { frame, .. } => {
            near(frame.origin)
        }
        Surface::BallPatch { center, .. } => near(*center),
        Surface::Spline { points, .. } => points.iter().flatten().all(|p| near(*p)),
        Surface::RationalSpline { homogeneous, .. } => homogeneous.iter().flatten().all(|h| near_homogeneous(*h)),
        Surface::PlacedRevolution { matrix, .. } => matrix.iter().all(|column| near_homogeneous(*column)),
        Surface::Blend { .. } => true,
        Surface::Sweep { definition } => {
            let SweepMotion::Screw { origin, .. } = &definition.motion;
            curve_near(&definition.profile) && near(*origin) && definition.normal_offset.is_none_or(|offset| offset.points.into_iter().all(near))
        }
    }
}

/// `a · b` of column-major 4×4 matrices.
fn compose(a: &[[f64; 4]; 4], b: &[[f64; 4]; 4]) -> [[f64; 4]; 4] {
    let mut out = [[0.0; 4]; 4];
    for (col, out_col) in out.iter_mut().enumerate() {
        for (row, cell) in out_col.iter_mut().enumerate() {
            *cell = (0..4).map(|k| a[k][row] * b[col][k]).sum();
        }
    }
    out
}

/// This record moved by `motion` (module docs): topology, parameters and pcurves unchanged.
/// A blend by its definition moves as the kernel moves it ([`Rigid::blend`]); `None` when the
/// rotation is only near orthonormal, for an edge whose curve is on a blend, and for a definition
/// of a form not known to move.
///
/// An offset face's bound is the distance its record's reader proves for the numbers it reads
/// ([`solidcore_ops::blend_definition::offset_bound`]), proved here for the moved numbers, as the
/// kernel's writer proves it for the numbers it writes: a bound carried over the motion would
/// hold, but the reader's proof on the moved numbers could come out above it and refuse the
/// face. A proof that fails (a cancel) leaves the face its net alone, without its definition,
/// rather than a bound its reader might refuse (logged).
pub fn moved(brep: &Brep, motion: &Rigid) -> Option<Brep> {
    let mut out = moved_record(brep, motion)?;
    let _ = reprove_offset_bounds(&mut out, false);
    Some(out)
}

/// [`moved`] for serialization: fails only if a Stop cancels re-proving an offset face's bound,
/// instead of silently dropping the offset definition and keeping only its NURBS net. Any other
/// proof error falls back to keeping the net alone (logged), as [`moved`] does.
pub(crate) fn moved_strict(brep: &Brep, motion: &Rigid) -> Option<crate::Result<Brep>> {
    let mut out = moved_record(brep, motion)?;
    match reprove_offset_bounds(&mut out, true) {
        Ok(()) => Some(Ok(out)),
        Err(e) => Some(Err(e)),
    }
}

fn reprove_offset_bounds(out: &mut Brep, strict_stop: bool) -> crate::Result<()> {
    for (i, f) in out.faces.iter_mut().enumerate() {
        let proved = match (&f.surface, &f.nurbs) {
            (Surface::Blend { definition }, Some(net)) => match definition.as_ref() {
                BlendDefinition::Offset(o) => {
                    if strict_stop {
                        if crate::watch::stopped() {
                            return Err(crate::KernelError::Stopped(format!("face {i} of a moved record offset bound: cancelled")));
                        }
                        crate::watch::under_stop(|| solidcore_ops::blend_definition::offset_bound(o, net))
                    } else {
                        solidcore_ops::blend_definition::offset_bound(o, net)
                    }
                }
                _ => continue,
            },
            _ => continue,
        };
        match proved {
            Ok(bound) => {
                if let Surface::Blend { definition } = &mut f.surface
                    && let BlendDefinition::Offset(o) = definition.as_mut()
                {
                    o.bound = bound;
                }
            }
            Err(e) => {
                if strict_stop {
                    let err = crate::body::ops_failure(&format!("face {i} of a moved record offset bound"), e);
                    if matches!(err, crate::KernelError::Stopped(_)) {
                        return Err(err);
                    }
                    log::warn!("face {i} of a moved record keeps its net alone: its offset's bound was not proved again ({err})");
                } else {
                    log::warn!("face {i} of a moved record keeps its net alone: its offset's bound was not proved again ({e})");
                }
                if let Some(net) = f.nurbs.take() {
                    f.surface = net.into_inner();
                }
            }
        }
    }
    Ok(())
}

/// [`moved`] with each offset face's bound as it was, not proved for the moved numbers: whether
/// and how the record moves, for what reads no bound.
pub(crate) fn moved_record(brep: &Brep, motion: &Rigid) -> Option<Brep> {
    let mut out = brep.clone();
    for f in &mut out.faces {
        f.surface = motion.surface(&f.surface)?;
        f.nurbs = match f.nurbs.as_deref() {
            Some(n) => Some(motion.surface(n)?.into()),
            None => None,
        };
        take_in_rounding(&mut f.surface, f.nurbs.as_deref())?;
    }
    for e in &mut out.edges {
        // An edge on a blend or sweep by its definition is the kernel's: its curve's copy of the
        // surface keeps no net of its own to take in the rounding by.
        if matches!(&e.curve, Curve::SurfaceIntersection { surfaces, .. } if surfaces.iter().any(|s| matches!(**s, Surface::Blend { .. } | Surface::Sweep { .. })))
        {
            return None;
        }
        e.curve = motion.curve(&e.curve)?;
        e.nurbs = match e.nurbs.as_deref() {
            Some(n) => Some(motion.curve(n)?.into()),
            None => None,
        };
    }
    for v in &mut out.vertices {
        v.point = motion.point(v.point);
    }
    Some(out)
}

/// The bound of a face's definition `surface`, moved with its `net`: a procedural blend's net is
/// the face's NURBS form, and its bound takes in the rounding of moving it, as the kernel's move
/// does; so does a screw sweep's. Other surfaces have no such bound and stay as they are.
pub(crate) fn take_in_rounding(surface: &mut Surface, net: Option<&Surface>) -> Option<()> {
    let bound = match surface {
        Surface::Blend { definition } => match definition.as_mut() {
            BlendDefinition::Procedural(d) => &mut d.bound,
            _ => return Some(()),
        },
        Surface::Sweep { definition } => &mut definition.bound,
        _ => return Some(()),
    };
    *bound = widened(*bound, face_net(net?)?);
    Some(())
}

/// Whether `brep` is `source` moved by `motion`, whatever made it: the same record, its vertices
/// and the numbers of its planes, lines and splines within `source`'s tolerance of where `motion`
/// puts them (a motion made in several steps rounds otherwise).
pub(crate) fn is_moved(brep: &Brep, source: &Brep, motion: &Rigid) -> bool {
    // Moved nowhere: the record as it is, whatever kinds of surface it has. Moving it all the same
    // rounds the numbers of a torus, say, which are compared exactly below.
    if *motion == Rigid::STILL && brep == source {
        return true;
    }
    let Some(mut moved) = moved_record(source, motion) else { return false };
    let mut brep = brep.clone();
    let (want, at) = (points_of(&mut moved), points_of(&mut brep));
    if want.len() != at.len() {
        return false;
    }
    for (want, at) in want.into_iter().zip(at) {
        if want.iter().zip(&*at).all(|(a, b)| (a - b).abs() <= source.tolerance) {
            *want = *at;
        }
    }
    moved == brep
}

/// The vertices of a record and the numbers of its planes, lines and splines.
fn points_of(brep: &mut Brep) -> Vec<&mut [f64; 3]> {
    let mut points = Vec::new();
    for s in brep.faces.iter_mut().flat_map(|f| std::iter::once(&mut f.surface).chain(f.nurbs.as_deref_mut())) {
        match s {
            Surface::Plane { origin, u_axis, v_axis } => points.extend([origin, u_axis, v_axis]),
            Surface::Spline { points: net, .. } => points.extend(net.iter_mut().flatten()),
            _ => {}
        }
    }
    for c in brep.edges.iter_mut().flat_map(|e| std::iter::once(&mut e.curve).chain(e.nurbs.as_deref_mut())) {
        match c {
            Curve::Line { start, end } => points.extend([start, end]),
            Curve::Spline { points: controls, .. } => points.extend(controls),
            _ => {}
        }
    }
    points.extend(brep.vertices.iter_mut().map(|v| &mut v.point));
    points
}

/// A linear map that keeps handedness (rows of a matrix with positive determinant) and a
/// translation: `p ↦ linear · p + translation`.
struct Affine {
    linear: [[f64; 3]; 3],
    translation: [f64; 3],
}

impl Affine {
    fn direction(&self, d: [f64; 3]) -> [f64; 3] {
        self.linear.map(|row| row[0] * d[0] + row[1] * d[1] + row[2] * d[2])
    }

    fn point(&self, p: [f64; 3]) -> [f64; 3] {
        let r = self.direction(p);
        [r[0] + self.translation[0], r[1] + self.translation[1], r[2] + self.translation[2]]
    }

    /// A homogeneous control point `[x w, y w, z w, w]`: the point moves, its weight stays.
    fn homogeneous(&self, h: [f64; 4]) -> [f64; 4] {
        let r = self.direction([h[0], h[1], h[2]]);
        let w = h[3];
        [r[0] + w * self.translation[0], r[1] + w * self.translation[1], r[2] + w * self.translation[2], w]
    }

    /// The curve mapped with its parameter, when its kind is one an affine map keeps whatever
    /// the map: lines, polylines and splines.
    fn curve(&self, c: &Curve) -> Option<Curve> {
        Some(match c {
            Curve::Line { start, end } => Curve::Line { start: self.point(*start), end: self.point(*end) },
            Curve::Polyline { points } => Curve::Polyline { points: points.iter().map(|p| self.point(*p)).collect() },
            Curve::Spline { knots, points } => Curve::Spline { knots: knots.clone(), points: points.iter().map(|p| self.point(*p)).collect() },
            Curve::RationalSpline { knots, homogeneous } => {
                Curve::RationalSpline { knots: knots.clone(), homogeneous: homogeneous.iter().map(|h| self.homogeneous(*h)).collect() }
            }
            Curve::SurfaceIntersection { surfaces, leader, tolerance } => Curve::SurfaceIntersection {
                surfaces: [Box::new(self.surface(&surfaces[0])?), Box::new(self.surface(&surfaces[1])?)],
                leader: Box::new(self.curve(leader)?),
                tolerance: tolerance * self.stretch(),
            },
            // A conic is a label on its NURBS form, which holds its parameter ([`Affine::conic`]).
            Curve::Circle { .. } | Curve::Ellipse { .. } => return None,
        })
    }

    /// The ellipse a circle or ellipse maps to, as a label: its parameter is its NURBS form's.
    /// `origin + p cos t + q sin t` is `origin + e₁ cos(t − t₀) + e₂ sin(t − t₀)` with the
    /// conjugate diameters e₁ and e₂ perpendicular at `tan 2t₀ = 2 p·q / (p·p − q·q)`.
    fn conic(&self, c: &Curve) -> Option<Curve> {
        let (frame, radii) = match c {
            Curve::Circle { frame, radius } => (frame, [*radius; 2]),
            Curve::Ellipse { frame, radii } => (frame, *radii),
            _ => return None,
        };
        let p = self.direction(frame.x_axis).map(|x| x * radii[0]);
        let q = self.direction(frame.y_axis).map(|x| x * radii[1]);
        let t0 = 0.5 * (2.0 * dot(p, q)).det_atan2(dot(p, p) - dot(q, q));
        let (sin, cos) = t0.det_sin_cos();
        let e1: [f64; 3] = std::array::from_fn(|i| cos * p[i] + sin * q[i]);
        let e2: [f64; 3] = std::array::from_fn(|i| cos * q[i] - sin * p[i]);
        let (r1, x_axis) = unit(e1)?;
        let along = dot(e2, x_axis);
        let (_, y_axis) = unit(std::array::from_fn(|i| e2[i] - along * x_axis[i]))?;
        let r2 = dot(e2, e2).sqrt();
        Some(Curve::Ellipse { frame: Frame { origin: self.point(frame.origin), x_axis, y_axis }, radii: [r1, r2] })
    }

    /// The surface mapped with its (u, v), when its kind is one an affine map keeps whatever the
    /// map: planes and splines.
    fn surface(&self, s: &Surface) -> Option<Surface> {
        Some(match s {
            Surface::Plane { origin, u_axis, v_axis } => {
                Surface::Plane { origin: self.point(*origin), u_axis: self.direction(*u_axis), v_axis: self.direction(*v_axis) }
            }
            Surface::PlaneThrough { origin, u_point, v_point } => {
                Surface::PlaneThrough { origin: self.point(*origin), u_point: self.point(*u_point), v_point: self.point(*v_point) }
            }
            Surface::Spline { u_knots, v_knots, points } => Surface::Spline {
                u_knots: u_knots.clone(),
                v_knots: v_knots.clone(),
                points: points.iter().map(|row| row.iter().map(|p| self.point(*p)).collect()).collect(),
            },
            Surface::RationalSpline { u_knots, v_knots, homogeneous } => Surface::RationalSpline {
                u_knots: u_knots.clone(),
                v_knots: v_knots.clone(),
                homogeneous: solidcore_ops::affine::moved_net(u_knots, v_knots, homogeneous, |h| self.homogeneous(h)).ok()?,
            },
            Surface::Cylinder { .. }
            | Surface::Cone { .. }
            | Surface::Sphere { .. }
            | Surface::BallPatch { .. }
            | Surface::Torus { .. }
            | Surface::PlacedRevolution { .. }
            | Surface::Blend { .. }
            | Surface::Sweep { .. } => return None,
        })
    }

    /// At least how much the map lengthens any distance: √(‖L‖₁ ‖L‖∞) bounds the largest
    /// singular value, and is it for a diagonal map. Tolerances grow by this.
    fn stretch(&self) -> f64 {
        let l = &self.linear;
        let rows = (0..3).map(|i| l[i].iter().map(|x| x.abs()).sum::<f64>()).fold(0.0, f64::max);
        let columns = (0..3).map(|j| (0..3).map(|i| l[i][j].abs()).sum::<f64>()).fold(0.0, f64::max);
        (rows * columns).sqrt()
    }
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The length of `v` and `v` over it, or `None` for a zero vector.
fn unit(v: [f64; 3]) -> Option<(f64, [f64; 3])> {
    let length = dot(v, v).sqrt();
    (length > 0.0 && length.is_finite()).then(|| (length, v.map(|x| x / length)))
}

/// This record mapped by a column-major affine matrix that keeps handedness (a scaling or shear,
/// rigid or not), topology, parameters and pcurves unchanged, its tolerances grown with it; or
/// `None` when the matrix reflects or is degenerate, or a face or edge is of a kind whose image
/// is not of that kind with the same parameters (the analytic surfaces other than planes). A
/// circle or ellipse becomes an ellipse, its NURBS form mapped with its parameter.
pub fn mapped(brep: &Brep, m: &[[f64; 4]; 4]) -> Option<Brep> {
    if m.iter().flatten().any(|x| !x.is_finite()) || m[0][3] != 0.0 || m[1][3] != 0.0 || m[2][3] != 0.0 || m[3][3] != 1.0 {
        return None;
    }
    let linear = [[m[0][0], m[1][0], m[2][0]], [m[0][1], m[1][1], m[2][1]], [m[0][2], m[1][2], m[2][2]]];
    let [a, b, c] = linear;
    let det = a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0]) + a[2] * (b[0] * c[1] - b[1] * c[0]);
    if det.is_nan() || det <= 0.0 {
        return None;
    }
    let map = Affine { linear, translation: [m[3][0], m[3][1], m[3][2]] };
    let stretch = map.stretch();
    let mut out = brep.clone();
    out.tolerance *= stretch;
    for f in &mut out.faces {
        if f.nurbs.is_some() {
            return None;
        }
        f.surface = map.surface(&f.surface)?;
    }
    for e in &mut out.edges {
        match e.nurbs.as_deref() {
            Some(nurbs) => {
                e.nurbs = Some(map.curve(nurbs)?.into());
                e.curve = match e.curve {
                    Curve::Circle { .. } | Curve::Ellipse { .. } => map.conic(&e.curve)?,
                    _ => map.curve(&e.curve)?,
                };
            }
            None => e.curve = map.curve(&e.curve)?,
        }
        e.tolerance *= stretch;
    }
    for v in &mut out.vertices {
        v.point = map.point(v.point);
        v.tolerance *= stretch;
    }
    Some(out)
}

/// Whether a column-major affine matrix keeps lengths: a rigid motion or a reflection.
pub(crate) fn keeps_lengths(m: &[[f64; 4]; 4]) -> bool {
    Rigid::of_matrix(m).is_some() || Reflection::of_matrix(m).is_some()
}

/// A reflection: an orthonormal linear part with determinant −1 (a mirror in a plane, with any
/// rotation) and a translation. It keeps lengths and angles, so every parameter, pcurve and
/// tolerance stays as it is; it turns handedness over, so each surface's natural normal
/// (∂S/∂u × ∂S/∂v) comes out against the image of the old one.
struct Reflection(Affine);

impl Reflection {
    /// The reflection of a column-major affine matrix, or `None` when it is not one (within
    /// [`ORTHONORMAL`], as [`Rigid::of_matrix`] reads a rotation).
    fn of_matrix(m: &[[f64; 4]; 4]) -> Option<Reflection> {
        if m.iter().flatten().any(|x| !x.is_finite()) || m[0][3] != 0.0 || m[1][3] != 0.0 || m[2][3] != 0.0 || m[3][3] != 1.0 {
            return None;
        }
        let linear = [[m[0][0], m[1][0], m[2][0]], [m[0][1], m[1][1], m[2][1]], [m[0][2], m[1][2], m[2][2]]];
        let column = |j: usize| [linear[0][j], linear[1][j], linear[2][j]];
        for i in 0..3 {
            for j in 0..3 {
                let want = if i == j { 1.0 } else { 0.0 };
                if (dot(column(i), column(j)) - want).abs() > ORTHONORMAL {
                    return None;
                }
            }
        }
        let [a, b, c] = linear;
        let det = a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0]) + a[2] * (b[0] * c[1] - b[1] * c[0]);
        ((det + 1.0).abs() <= ORTHONORMAL).then_some(Reflection(Affine { linear, translation: [m[3][0], m[3][1], m[3][2]] }))
    }

    /// A frame's image as a frame: its x and y axes reflected (a frame's z is x × y, so it comes
    /// out against the image of the old z), which keeps the parameter of a circle or ellipse on it.
    fn frame(&self, f: &Frame) -> Option<Frame> {
        let [x_axis, y_axis] = solidcore_ops::affine::orthonormal_axes(self.0.direction(f.x_axis), self.0.direction(f.y_axis)).ok()?;
        Some(Frame { origin: self.0.point(f.origin), x_axis, y_axis })
    }

    /// The curve reflected with its parameter: lines, polylines, splines, conics and
    /// intersections of planes and splines.
    fn curve(&self, c: &Curve) -> Option<Curve> {
        Some(match c {
            Curve::Circle { frame, radius } => Curve::Circle { frame: self.frame(frame)?, radius: *radius },
            Curve::Ellipse { frame, radii } => Curve::Ellipse { frame: self.frame(frame)?, radii: *radii },
            Curve::SurfaceIntersection { surfaces, leader, tolerance } => Curve::SurfaceIntersection {
                surfaces: [Box::new(self.surface(&surfaces[0])?), Box::new(self.surface(&surfaces[1])?)],
                leader: Box::new(self.curve(leader)?),
                tolerance: *tolerance,
            },
            other => self.0.curve(other)?,
        })
    }

    /// The column-major affine matrix of this reflection.
    fn matrix(&self) -> [[f64; 4]; 4] {
        let (l, t) = (self.0.linear, self.0.translation);
        [[l[0][0], l[1][0], l[2][0], 0.0], [l[0][1], l[1][1], l[2][1], 0.0], [l[0][2], l[1][2], l[2][2], 0.0], [t[0], t[1], t[2], 1.0]]
    }

    /// The surface reflected with its (u, v): planes and splines. A plane's axes go as a rigid
    /// motion carries them ([`Rigid`]): a reflection keeps lengths and angles too, so each axis
    /// keeps its length and square axes stay square. `rigid_plane_axes` reads no handedness: it
    /// keeps the new v on the side of the mapped v, so the pair it gives is the reflected pair,
    /// and the plane's normal comes out against the image of the old one. A plane's axes are not
    /// always unit: a scaling maps them with the plane's parameters ([`mapped`]), and made unit
    /// here they put every pcurve off its edge (tangency-labs/solidcore#3675).
    fn surface(&self, s: &Surface) -> Option<Surface> {
        Some(match s {
            Surface::Plane { origin, u_axis, v_axis } => {
                let [u_axis, v_axis] = solidcore_ops::affine::rigid_plane_axes(&self.matrix(), *u_axis, *v_axis).ok()?;
                Surface::Plane { origin: self.0.point(*origin), u_axis, v_axis }
            }
            other => self.0.surface(other)?,
        })
    }
}

/// This record reflected by a column-major affine matrix whose linear part is orthonormal with
/// determinant −1 (a mirror in a plane, with any rotation and translation), in canonical order,
/// with where each face, edge and vertex was ([`Brep::canonical`]); `None` when the matrix is not
/// such a reflection or a face or edge is of a kind whose image is not of that kind with the same
/// parameters (the analytic surfaces other than planes, a face on its own NURBS form, a blend or
/// sweep by its definition).
///
/// Every point and control point is reflected; parameters, pcurves, domains and tolerances stay.
/// Each surface's natural normal comes out against the image of its old one while a face's
/// loops stay counter-clockwise in (u, v), so each shell uses each face from its other side, and
/// every edge's radial cycle runs the other way round it. The canonical walk takes a face used
/// from its other side backwards (docs/native-brep.md, "Canonical order"), so edges and vertices
/// are numbered again; faces keep their order. The result is the B-rep's mirror image exactly,
/// as a rigid motion's is ([`moved`]), with no trim curve made again.
pub fn reflected(brep: &Brep, m: &[[f64; 4]; 4]) -> Option<solidcore_record::brep::part::Part> {
    let map = Reflection::of_matrix(m)?;
    let mut out = brep.clone();
    for f in &mut out.faces {
        if f.nurbs.is_some() {
            return None;
        }
        f.surface = map.surface(&f.surface)?;
    }
    for e in &mut out.edges {
        e.nurbs = match e.nurbs.as_deref() {
            Some(n) => Some(map.curve(n)?.into()),
            None => None,
        };
        e.curve = map.curve(&e.curve)?;
        // The primary use stays first; the rest of the cycle goes the other way round.
        if let Some(rest) = e.uses.get_mut(1..) {
            rest.reverse();
        }
    }
    for v in &mut out.vertices {
        v.point = map.0.point(v.point);
    }
    for s in &mut out.shells {
        if let solidcore_record::brep::Shell::Faces { faces, .. } = s {
            for f in faces {
                f.forward = !f.forward;
            }
        }
    }
    out.canonical().ok()
}
