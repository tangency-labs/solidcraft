//! Where a point of a face lies in the image: the face's points carried into a flat (Wrap or
//! Project), then into the image's own millimetres, centred on the anchor and turned by the angle.

use cad_values::Vec3;
use solidcraft_kernel::body::Body;
use solidcraft_kernel::{FaceSurface, developables, face_surface, probe};

use crate::ReliefError;

/// How the image is laid on the face.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mapping {
    /// Along the face, as a label: lengths on the face are lengths in the image. Exact on planes,
    /// cylinders and cones (the kernel's chart lays them flat keeping lengths); on spheres, tori
    /// and free-form faces the face's parameters scaled to lengths at the anchor (stretched away
    /// from it as the face curves). On a mesh body the image lies as projected, and raises along
    /// the surface's own normals.
    #[default]
    Wrap,
    /// Straight along the normal at the anchor, as a projector: the image looks right seen from
    /// that direction, and stretches where the face slopes away from it. On a mesh body it also
    /// raises along that direction, so it can stand on an earlier relief's walls.
    Project,
}

/// How the flat is made.
enum Flat {
    /// The kernel's chart (plane, cylinder, cone).
    Chart,
    /// The parameters scaled by the lengths of the surface's derivatives at the anchor.
    Scaled { su: f64, sv: f64 },
    /// Along the anchor's normal: the anchor, two unit directions square to the normal, the
    /// normal, and the sign that turns the surface's own normal (u × v) outward. Only the part of
    /// the face that faces the projector takes the image; a point facing away has none.
    Project { origin: Vec3, x: Vec3, y: Vec3, normal: Vec3, outward: f64 },
}

/// A face's map into the image.
pub(crate) struct FaceMap<'a> {
    body: &'a Body,
    face: usize,
    eval: probe::SurfaceEval,
    flat: Flat,
    /// The anchor's parameters, for unwrapping a periodic parameter near it.
    uv0: [f64; 2],
    periods: [Option<f64>; 2],
    /// The anchor in the flat.
    origin: [f64; 2],
    /// The image's x and y directions in the flat.
    ex: [f64; 2],
    ey: [f64; 2],
    /// How far a point may be from the surface and still be on it (mm).
    pub(crate) accept: f64,
    /// On a plane, the map as an affine one, worked out once ([`Affine`]).
    affine: Option<Affine>,
    /// Where the surface is known not to be.
    clear: Clear,
    /// The flat is the kernel's chart of a cylinder, which lays a turn round it straight.
    cylinder_chart: bool,
    /// The image's centre on the face, and the face's outward normal there.
    centre: Vec3,
    normal: Vec3,
}

/// The most spheres [`Clear`] keeps.
const MOST_CLEAR: usize = 1024;

/// Spheres the face's surface does not enter: round a point found off it, as wide as it is far
/// from it. The mesher asks the size at points of the body's other faces too, and on a turned
/// spline each of those is looked for from every start of the kernel's search before it is known to
/// be off the surface; a point well inside a sphere already found is off it at once.
#[derive(Default)]
struct Clear(std::sync::RwLock<Vec<(Vec3, f64)>>);

impl Clear {
    /// Whether `p` is in a sphere found before, farther than `reach` from the surface.
    fn holds(&self, p: Vec3, reach: f64) -> bool {
        self.0.read().is_ok_and(|found| found.iter().any(|(c, r)| *r > reach && dot(p - *c, p - *c) < (r - reach) * (r - reach)))
    }

    /// Keeps the sphere round `p`, `far` from the surface.
    fn add(&self, p: Vec3, far: f64) {
        if let Ok(mut found) = self.0.write()
            && found.len() < MOST_CLEAR
        {
            found.push((p, far));
        }
    }
}

/// A plane's map into the image, which is affine (a chart that keeps lengths, or a projection
/// along a fixed direction): a point on the plane, its unit normal, two unit directions along
/// it, and the image points of the point and of a millimetre along each direction from it. The
/// mesher asks the size at a point millions of times; through the surface, each asks the kernel
/// for the nearest point of the plane.
struct Affine {
    origin: Vec3,
    normal: Vec3,
    e1: Vec3,
    e2: Vec3,
    xy: [f64; 2],
    d1: [f64; 2],
    d2: [f64; 2],
}

pub(crate) fn dot(a: Vec3, b: Vec3) -> f64 {
    a.x * b.x + a.y * b.y + a.z * b.z
}

pub(crate) fn cross(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(a.y * b.z - a.z * b.y, a.z * b.x - a.x * b.z, a.x * b.y - a.y * b.x)
}

pub(crate) fn unit(a: Vec3) -> Option<Vec3> {
    let l = dot(a, a).sqrt();
    (l.is_finite() && l > 1e-12).then(|| Vec3::new(a.x / l, a.y / l, a.z / l))
}

fn v3(a: [f64; 3]) -> Vec3 {
    Vec3::new(a[0], a[1], a[2])
}

/// The way an unturned image's width runs on a face whose outward normal is `n`, so that it reads
/// upright seen from outside: on a face nearer level than upright (a top or a bottom), along
/// world X as the face lies, so a top seen from above reads as a page on the desk; on a steeper
/// one, level (square to world Z) and to the right, so its height runs up the face. The two meet
/// at 45°. `None` for a normal of no length.
pub(crate) fn upright(n: Vec3) -> Option<Vec3> {
    let z = Vec3::new(0.0, 0.0, 1.0);
    if dot(n, z).abs() > std::f64::consts::FRAC_1_SQRT_2 {
        let x = Vec3::new(1.0, 0.0, 0.0);
        unit(x - n * dot(x, n))
    } else {
        unit(cross(z, n))
    }
}

/// `d` taken into (-p/2, p/2] by whole periods.
fn near(d: f64, period: Option<f64>) -> f64 {
    match period {
        Some(p) if p > 0.0 => d - p * (d / p).round(),
        _ => d,
    }
}

impl<'a> FaceMap<'a> {
    /// The map of `face` of `body` with the image's centre at `anchor` (a point on the face,
    /// taken onto it), turned by `angle` (radians, counter-clockwise seen from outside).
    pub(crate) fn new(body: &'a Body, face: usize, anchor: Vec3, angle: f64, mapping: Mapping) -> Result<FaceMap<'a>, ReliefError> {
        let record = body.record();
        let Some(f) = record.faces.get(face) else {
            return Err(ReliefError::Input(format!("the body has no face {face}")));
        };
        let eval = probe::surface_eval(&f.surface).ok_or_else(|| ReliefError::Kernel(format!("face {face}'s surface does not evaluate")))?;
        let accept = (body.size() * 1e-6).max(1e-6);
        // The pick lies near the face; take it onto the surface.
        let reach = (body.size() * 1e-2).max(1e-3);
        let uv0 = probe::surface_project(&eval, [anchor.x, anchor.y, anchor.z], reach)
            .ok_or_else(|| ReliefError::Input("the image's centre is not on the face".into()))?;
        let (p0, su, sv) = probe::surface_derivs(&eval, uv0[0], uv0[1])
            .ok_or_else(|| ReliefError::Kernel(format!("face {face}'s surface does not evaluate at the centre")))?;
        let (p0, su, sv) = (v3(p0), v3(su), v3(sv));
        let off = anchor - p0;
        if !(dot(off, off).sqrt() <= reach) {
            return Err(ReliefError::Input("the image's centre is not on the face".into()));
        }
        let normal = probe::probe(body, "image relief: normal at the centre", |pr| pr.outward_normal(face, [p0.x, p0.y, p0.z]))
            .map_err(|e| ReliefError::Kernel(e.to_string()))?
            .and_then(|n| unit(v3(n)))
            .ok_or_else(|| ReliefError::Input("the image's centre is not on the face".into()))?;
        let kind = face_surface(body, face);
        let periods = match kind {
            Some(FaceSurface::Cylinder { .. } | FaceSurface::Cone { .. } | FaceSurface::Sphere { .. }) => [Some(std::f64::consts::TAU), None],
            Some(FaceSurface::Torus { .. }) => [Some(std::f64::consts::TAU), Some(std::f64::consts::TAU)],
            _ => [None, None],
        };
        let developable = matches!(kind, Some(FaceSurface::Plane { .. } | FaceSurface::Cylinder { .. } | FaceSurface::Cone { .. }));
        // The flat, and whether it reads the right way round seen from outside (`mirror`: it reads
        // as in a mirror, so the image's x runs the other way).
        let up = dot(cross(su, sv), normal);
        let (flat, origin, mirror) = match mapping {
            Mapping::Project => {
                let x = unit(su - normal * dot(su, normal))
                    .or_else(|| unit(cross(sv, normal)))
                    .ok_or_else(|| ReliefError::Kernel("no direction along the face at the centre".into()))?;
                let y = cross(normal, x);
                let outward = if up < 0.0 { -1.0 } else { 1.0 };
                (Flat::Project { origin: p0, x, y, normal, outward }, [0.0, 0.0], false)
            }
            Mapping::Wrap => {
                let chart = if developable {
                    developables::chart_point(&f.surface, 0.0, uv0).ok().zip(developables::chart_jacobian(&f.surface, 0.0, uv0).ok())
                } else {
                    None
                };
                match chart {
                    Some((origin, j)) => {
                        let det = j[0][0] * j[1][1] - j[0][1] * j[1][0];
                        (Flat::Chart, origin, det * up < 0.0)
                    }
                    None => {
                        let (lu, lv) = (dot(su, su).sqrt(), dot(sv, sv).sqrt());
                        if !(lu > 1e-9 && lv > 1e-9) {
                            return Err(ReliefError::Input(
                                "the image's centre is on a point of the face with no direction (a pole); move it".into(),
                            ));
                        }
                        (Flat::Scaled { su: lu, sv: lv }, [0.0, 0.0], up < 0.0)
                    }
                }
            }
        };
        let s = if mirror { -1.0 } else { 1.0 };
        let (c, sn) = (angle.cos(), angle.sin());
        let mut map = FaceMap {
            body,
            face,
            eval,
            flat,
            uv0,
            periods,
            origin,
            ex: [s * c, sn],
            ey: [-s * sn, c],
            accept,
            affine: None,
            clear: Clear::default(),
            cylinder_chart: false,
            centre: p0,
            normal,
        };
        map.cylinder_chart = matches!(map.flat, Flat::Chart) && matches!(kind, Some(FaceSurface::Cylinder { .. }));
        // On a flat face, and wherever the image is projected, Angle 0 lays the image upright
        // ([`upright`]); the flat's own x is the surface's first parameter, which runs whichever
        // way the face was made. The turn that brings it there is added to the angle.
        let level = matches!(kind, Some(FaceSurface::Plane { .. })) || matches!(mapping, Mapping::Project);
        if level
            && let Some((_, n, x)) = map.frame()
            && let Some(want) = upright(n)
        {
            let want = want * angle.cos() + cross(n, want) * angle.sin();
            let turned = angle + dot(n, cross(x, want)).atan2(dot(x, want));
            let (c, sn) = (turned.cos(), turned.sin());
            (map.ex, map.ey) = ([s * c, sn], [-s * sn, c]);
        }
        if let Some(FaceSurface::Plane { normal: n, point }) = kind {
            let n = n.vec();
            let e1 = unit(cross(n, if n.x.abs() < 0.9 { Vec3::new(1.0, 0.0, 0.0) } else { Vec3::new(0.0, 1.0, 0.0) }));
            if let Some(e1) = e1 {
                let e2 = cross(n, e1);
                let at = |q: Vec3| map.image_xy_on_surface(q, accept);
                let o = point + e1 * dot(p0 - point, e1) + e2 * dot(p0 - point, e2);
                if let (Some(xy), Some(x1), Some(x2)) = (at(o), at(o + e1), at(o + e2)) {
                    map.affine =
                        Some(Affine { origin: o, normal: n, e1, e2, xy, d1: [x1[0] - xy[0], x1[1] - xy[1]], d2: [x2[0] - xy[0], x2[1] - xy[1]] });
                }
            }
        }
        Ok(map)
    }

    /// The image's centre on the face, the face's outward normal there, and the way the image's x
    /// runs on the face there (a unit direction square to the normal): the direction along the
    /// face in which the image point moves straight along x, worked out from how it moves along
    /// two directions a step `h` long. `None` where the map gives the centre no image point or
    /// the image does not move with the face there.
    pub(crate) fn frame(&self) -> Option<(Vec3, Vec3, Vec3)> {
        let (c, n) = (self.centre, self.normal);
        let t1 = unit(cross(n, if n.x.abs() < 0.9 { Vec3::new(1.0, 0.0, 0.0) } else { Vec3::new(0.0, 1.0, 0.0) }))?;
        let t2 = cross(n, t1);
        // A step small beside the face, and far above rounding; the sag of a curved face over it
        // is within the step itself, which is how far off the face a point may be asked.
        let h = (self.body.size() * 1e-4).max(1e-4);
        let at = |p: Vec3| self.image_xy_within(p, h);
        let (o, a, b) = (at(c)?, at(c + t1 * h)?, at(c + t2 * h)?);
        let (j1, j2) = ([(a[0] - o[0]) / h, (a[1] - o[1]) / h], [(b[0] - o[0]) / h, (b[1] - o[1]) / h]);
        let det = j1[0] * j2[1] - j2[0] * j1[1];
        if !(det.abs() > 1e-12) {
            return None;
        }
        // The step (s, t) along (t1, t2) whose image step is along x alone: j1 s + j2 t = (1, 0).
        let (s, t) = (j2[1] / det, -j1[1] / det);
        Some((c, n, unit(t1 * s + t2 * t)?))
    }

    /// Whether the map takes the plane's shortcut ([`Affine`]).
    #[cfg(test)]
    pub(crate) fn is_affine(&self) -> bool {
        self.affine.is_some()
    }

    /// The image step (mm) of one turn round the face along its first closed parameter, when the
    /// face goes all the way round at the centre (a whole cylinder, sphere or torus) and the flat
    /// lays the turn straight: the kernel's chart of a cylinder, or scaled parameters. `None`
    /// otherwise (a plane, a cone's chart, a projection, a face cut short of a turn).
    pub(crate) fn turn(&self) -> Option<[f64; 2]> {
        let period = self.periods[0]?;
        let step = match &self.flat {
            Flat::Chart if self.cylinder_chart => {
                let f = self.body.record().faces.get(self.face)?;
                let at = |u: f64| developables::chart_point(&f.surface, 0.0, [u, self.uv0[1]]).ok();
                let (a, b) = (at(self.uv0[0])?, at(self.uv0[0] + period)?);
                [b[0] - a[0], b[1] - a[1]]
            }
            Flat::Scaled { su, .. } => [period * su, 0.0],
            _ => return None,
        };
        // All the way round: points every eighth of a turn from the centre lie on the face.
        let points: Vec<[f64; 3]> =
            (1..8).filter_map(|k| probe::surface_derivs(&self.eval, self.uv0[0] + period * f64::from(k) / 8.0, self.uv0[1]).map(|d| d.0)).collect();
        let tolerance = self.accept.max(self.body.size() * 1e-6);
        let round = points.len() == 7
            && probe::probe(self.body, "image relief: a face all the way round", |pr| {
                points.iter().all(|&p| pr.lies_on_face(self.face, p, tolerance))
            })
            .ok()?;
        let xy = [step[0] * self.ex[0] + step[1] * self.ex[1], step[0] * self.ey[0] + step[1] * self.ey[1]];
        (round && xy[0].is_finite() && xy[1].is_finite()).then_some(xy)
    }

    pub(crate) fn body(&self) -> &'a Body {
        self.body
    }

    pub(crate) fn face(&self) -> usize {
        self.face
    }

    /// The image point (mm from the image's centre, x right, y up) of `p`, a point within
    /// [`FaceMap::accept`] of the face's surface; `None` for one farther off or where the flat
    /// has no point.
    pub(crate) fn image_xy(&self, p: Vec3) -> Option<[f64; 2]> {
        self.image_xy_within(p, self.accept)
    }

    /// [`FaceMap::image_xy`] for a point within `reach` of the face's surface: the mesher asks
    /// for sizes at the middles of chords too, which lie inside a curved face by their sag.
    pub(crate) fn image_xy_within(&self, p: Vec3, reach: f64) -> Option<[f64; 2]> {
        let reach = reach.max(self.accept);
        if let Some(a) = &self.affine {
            let d = p - a.origin;
            if !(dot(d, a.normal).abs() <= reach) {
                return None;
            }
            let (s, t) = (dot(d, a.e1), dot(d, a.e2));
            let xy = [a.xy[0] + s * a.d1[0] + t * a.d2[0], a.xy[1] + s * a.d1[1] + t * a.d2[1]];
            return (xy[0].is_finite() && xy[1].is_finite()).then_some(xy);
        }
        self.image_xy_on_surface(p, reach)
    }

    /// [`FaceMap::image_xy_within`] through the surface itself (its nearest point to `p`), as on
    /// any face; on a plane, what [`Affine`] gives in a few products.
    pub(crate) fn image_xy_on_surface(&self, p: Vec3, reach: f64) -> Option<[f64; 2]> {
        let reach = reach.max(self.accept);
        if self.clear.holds(p, reach) {
            return None;
        }
        let Some(uv) = probe::surface_project(&self.eval, [p.x, p.y, p.z], reach) else {
            let nearest = probe::surface_project(&self.eval, [p.x, p.y, p.z], f64::INFINITY);
            if let Some((q, _, _)) = nearest.and_then(|uv| probe::surface_derivs(&self.eval, uv[0], uv[1])) {
                self.clear.add(p, dot(p - v3(q), p - v3(q)).sqrt());
            }
            return None;
        };
        // The projection finds the nearest point of the surface however far off `p` is (the
        // bottom of a plate under an image on its top): only a point on the surface is the face's.
        let (q, _, _) = probe::surface_derivs(&self.eval, uv[0], uv[1])?;
        if !(dot(p - v3(q), p - v3(q)).sqrt() <= reach) {
            return None;
        }
        let uv = [self.uv0[0] + near(uv[0] - self.uv0[0], self.periods[0]), self.uv0[1] + near(uv[1] - self.uv0[1], self.periods[1])];
        let flat = match &self.flat {
            Flat::Chart => {
                let f = self.body.record().faces.get(self.face)?;
                developables::chart_point(&f.surface, 0.0, uv).ok()?
            }
            Flat::Scaled { su, sv } => [(uv[0] - self.uv0[0]) * su, (uv[1] - self.uv0[1]) * sv],
            Flat::Project { origin, x, y, normal, outward } => {
                let (_, su, sv) = probe::surface_derivs(&self.eval, uv[0], uv[1])?;
                if outward * dot(cross(v3(su), v3(sv)), *normal) <= 0.0 {
                    return None;
                }
                let d = p - *origin;
                [dot(d, *x), dot(d, *y)]
            }
        };
        let d = [flat[0] - self.origin[0], flat[1] - self.origin[1]];
        let xy = [d[0] * self.ex[0] + d[1] * self.ex[1], d[0] * self.ey[0] + d[1] * self.ey[1]];
        (xy[0].is_finite() && xy[1].is_finite()).then_some(xy)
    }
}
