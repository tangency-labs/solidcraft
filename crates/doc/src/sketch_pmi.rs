//! A design's sketch dimensions that are part of its PMI (RFC 0025 §4.3, #39134): each one of an
//! ordinary sketch with a tolerance, or marked exact. A tolerance is typed once, where the size is;
//! the PMI list, its check and a STEP file read it here, with the faces of the part it is on.
//!
//! A dimension is put on faces its sketch's curves made, found by their persistent names
//! (`F2:side:c1`, and the pieces of one a later feature cut), and only where they are what it
//! measures: exact cylinders about its circle, or flat faces square to it through its ends. A copy a
//! pattern or a mirror made isn't one of them. One that isn't found, or that several bodies fit, says
//! why instead; it is never put on the nearest face.

use cad_geom::vec_geom::{line_point_distance, polyline_distance};
use cad_values::{Plane, Vec2, Vec3};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::{FaceSurface, face_surface};
use solidcraft_sketch::{Constraint, ConstraintKind, CurveKind, DimFrame, DimensionRole, dim_frame};

use crate::drawing::dimension::{MAX_CANDIDATES, gone};
use crate::model_ref::{Candidate, ModelFace, Status};
use crate::persistent_name::{Base, FaceName, FeatureId, Role, Suffix};
use crate::{Document, FeatureKind, Model, ModelState, SolvedSketch, naming};

/// How far a face may lie from where the sketch has it, mm for each mm of its size and at least:
/// both come from exact geometry.
const AGREES: f64 = 1e-6;
/// How near the cosine of the angle between a flat face's normal and the dimension is to 1.
const SQUARE: f64 = 1.0 - 1e-12;

/// A sketch dimension that is part of the design's PMI, and the faces it is on.
#[derive(Clone, Debug)]
pub struct SketchPmi {
    /// Its sketch: the feature, its name and its component.
    pub sketch: u64,
    pub name: String,
    pub component: u64,
    /// The dimension with the value the model has now, or as saved when its sketch isn't in it.
    pub dimension: Constraint,
    /// Where it is on the part, or why that can't be told.
    pub on: std::result::Result<On, Status>,
}

/// What of the part a sketch dimension measures. The faces are all of one body.
#[derive(Clone, Debug, PartialEq)]
pub enum On {
    /// A diameter or radius: the cylinder its circle or arc made, in one face or more.
    Round(Vec<ModelFace>),
    /// A length: from one of these to the other.
    Between(End, End),
    /// An angle: between the flat faces its two lines made.
    Angle(Vec<ModelFace>, Vec<ModelFace>),
}

/// One end of a length.
#[derive(Clone, Debug, PartialEq)]
pub enum End {
    /// A flat face square to the length, in one piece or more.
    Flat(Vec<ModelFace>),
    /// The axis of the cylinder this face is on.
    Axis(ModelFace),
}

impl End {
    fn faces(&self) -> &[ModelFace] {
        match self {
            End::Flat(faces) => faces,
            End::Axis(face) => std::slice::from_ref(face),
        }
    }
}

impl On {
    /// The faces it names, each once.
    pub fn faces(&self) -> Vec<&ModelFace> {
        let (from, to) = match self {
            On::Round(faces) => (faces.as_slice(), &[][..]),
            On::Between(from, to) => (from.faces(), to.faces()),
            On::Angle(from, to) => (from.as_slice(), to.as_slice()),
        };
        let mut faces: Vec<&ModelFace> = Vec::new();
        for face in from.iter().chain(to) {
            if !faces.contains(&face) {
                faces.push(face);
            }
        }
        faces
    }
}

/// Whether `c`, of an ordinary sketch, is part of the design's PMI: a dimension with a tolerance, or
/// an exact one. Any other only sizes the sketch.
pub fn is_pmi(c: &Constraint) -> bool {
    c.kind.is_dimension() && (c.tolerance.is_some() || c.role == DimensionRole::Exact)
}

impl Document {
    /// Whether the design has PMI a STEP file can hold: on its annotation planes, or a sketch
    /// dimension's.
    pub fn has_pmi(&self) -> bool {
        self.annotations.has_pmi()
            || self.features.iter().any(|f| matches!(&f.kind, FeatureKind::Sketch { sketch, .. } if sketch.constraints.iter().any(is_pmi)))
    }

    /// Every sketch dimension that is part of the design's PMI ([`is_pmi`]), in timeline order, then
    /// the sketch's own, with the faces of `model` (this design's) it is on.
    pub fn sketch_pmi(&self, model: &Model) -> Vec<SketchPmi> {
        let state = model.state();
        let mut out = Vec::new();
        for f in &self.features {
            let FeatureKind::Sketch { sketch, .. } = &f.kind else { continue };
            let mut wanted = sketch.constraints.iter().filter(|c| is_pmi(c)).peekable();
            if wanted.peek().is_none() {
                continue;
            }
            let made = state.sketch(f.id).map(|solved| Made::of(self, model, &state, solved));
            for c in wanted {
                let now = made.as_ref().and_then(|made| made.solved.sketch.constraints.iter().find(|x| x.id == c.id));
                let on = match (&made, now) {
                    (Some(made), Some(now)) => made.on(now),
                    _ => Err(gone(model, &[FeatureId(f.id)], format!("sketch `{}` isn't in the model now", f.name))),
                };
                let dimension = now.unwrap_or(c).clone();
                out.push(SketchPmi { sketch: f.id, name: f.name.clone(), component: f.component, dimension, on });
            }
        }
        out
    }
}

/// A face one of a sketch's curves made.
struct Wall {
    /// Its body and itself, by index.
    body: usize,
    face: usize,
    /// The curve's id.
    curve: String,
    surface: Option<FaceSurface>,
}

/// A solved sketch and the faces of the model its curves made.
struct Made<'a> {
    model: &'a Model,
    state: &'a ModelState,
    solved: &'a SolvedSketch,
    /// The features built from the sketch.
    users: Vec<FeatureId>,
    walls: Vec<Wall>,
}

impl<'a> Made<'a> {
    fn of(doc: &Document, model: &'a Model, state: &'a ModelState, solved: &'a SolvedSketch) -> Made<'a> {
        let users: Vec<FeatureId> =
            doc.features.iter().filter(|f| f.kind.input_sketches().contains(&solved.feature)).map(|f| FeatureId(f.id)).collect();
        let mut walls = Vec::new();
        for (body, b) in state.bodies.iter().enumerate().filter(|(_, b)| !users.is_empty() && !b.body.is_mesh()) {
            for (face, name) in naming::face_names(b).iter().enumerate() {
                if let Some(curve) = curve_of(name, &users) {
                    walls.push(Wall { body, face, curve, surface: face_surface(&b.body, face) });
                }
            }
        }
        Made { model, state, solved, users, walls }
    }

    /// What of the part dimension `c` of the sketch measures, or why that can't be told.
    fn on(&self, c: &Constraint) -> std::result::Result<On, Status> {
        if self.users.is_empty() {
            return Err(Status::Unmeasurable("no feature is made from its sketch yet, so it measures no face of the part".into()));
        }
        let direction = match dim_frame(&self.solved.sketch, &c.kind) {
            Some(DimFrame::Linear { dir, .. }) => Some(self.solved.plane.dir_to_world(dir)),
            _ => None,
        };
        match (&c.kind, direction) {
            (ConstraintKind::Radius { c: curve, .. } | ConstraintKind::Diameter { c: curve, .. }, _) => self.round(*curve),
            (
                ConstraintKind::Distance { p, q, .. } | ConstraintKind::DistanceX { p, q, .. } | ConstraintKind::DistanceY { p, q, .. },
                Some(along),
            ) => {
                let (from, to) = (self.ends_at(*p, along)?, self.ends_at(*q, along)?);
                self.between(from, to, c.kind.value().zip(self.apart(*p, *q)))
            }
            (ConstraintKind::Length { l, .. }, Some(along)) => {
                let (a, b) = self.line(*l)?;
                self.between(self.ends_at(a, along)?, self.ends_at(b, along)?, None)
            }
            (ConstraintKind::PointLineDistance { p, l, .. }, Some(along)) => {
                let (start, _) = self.line(*l)?;
                let square = Plane::from_normal(self.world(start)?, along).ok_or_else(no_place)?;
                let on_line = self.flat(&square, |curve| curve == *l)?;
                self.between(self.ends_at(*p, along)?, on_line, None)
            }
            (ConstraintKind::Angle { a, b, .. }, _) => {
                let wall = |l: usize| {
                    let (start, end) = self.line(l)?;
                    let (start, end) = (self.world(start)?, self.world(end)?);
                    let square = Plane::new(start, end - start, self.solved.plane.normal()).ok_or_else(no_place)?;
                    self.flat(&square, |curve| curve == l)
                };
                let (from, to) = (wall(*a)?, wall(*b)?);
                match self.between(from, to, None)? {
                    On::Between(End::Flat(from), End::Flat(to)) => Ok(On::Angle(from, to)),
                    _ => Err(no_place()),
                }
            }
            _ => Err(Status::Unmeasurable("this kind of sketch dimension isn't put on the part's faces yet".into())),
        }
    }

    /// The cylinder circle or arc `curve` made, on one body.
    fn round(&self, curve: usize) -> std::result::Result<On, Status> {
        let found = self.cylinders(curve)?;
        let body = self.one_body(found.iter().map(|w| w.body).collect(), &found)?;
        Ok(On::Round(found.iter().filter(|w| w.body == body).map(|w| self.named(w)).collect()))
    }

    /// The faces circle or arc `curve` made that are cylinders of its radius about its centre.
    fn cylinders(&self, curve: usize) -> std::result::Result<Vec<&Wall>, Status> {
        let sketch = &self.solved.sketch;
        let (Some(CurveKind::Circle { .. } | CurveKind::Arc { .. }), Some(centre), Some(radius)) =
            (sketch.curves.get(curve).map(|c| &c.kind), sketch.center(curve), sketch.radius(curve))
        else {
            return Err(Status::Unmeasurable("it measures no circle or arc".into()));
        };
        let (centre, normal, within) = (self.solved.plane.to_world(centre), self.solved.plane.normal(), AGREES * radius.max(1.0));
        let made = self.made_by(|c| c == curve)?;
        let round: Vec<&Wall> = made
            .into_iter()
            .filter(|w| match w.surface {
                // About the same line: a point of its axis is on the circle's, and the tip of its
                // unit axis from the origin on that line through the origin.
                Some(FaceSurface::Cylinder { origin, axis, radius: r }) => {
                    (r - radius).abs() <= within
                        && line_point_distance(centre, normal, origin) <= within
                        && line_point_distance(Vec3::ZERO, normal, axis.into()) <= AGREES
                }
                _ => false,
            })
            .collect();
        if round.is_empty() {
            let id = self.id(curve);
            return Err(Status::Unmeasurable(format!("the face curve `{id}` made is not a cylinder of the sketch's radius (a tapered one is not)")));
        }
        Ok(round)
    }

    /// What of the part lies at sketch point `p`, for a length running `along` there: the axis of the
    /// circle it is the centre of, else the flat faces through it square to the length.
    fn ends_at(&self, p: usize, along: Vec3) -> std::result::Result<Ends<'_>, Status> {
        let sketch = &self.solved.sketch;
        let at = self.world(p)?;
        let round = |own: bool| {
            sketch.curves.iter().enumerate().filter_map(move |(i, curve)| match curve.kind {
                CurveKind::Circle { c, .. } | CurveKind::Arc { c, .. } if !curve.construction => {
                    let same = if own { c == p } else { self.apart(c, p).is_some_and(|d| d <= AGREES) };
                    same.then_some(i)
                }
                _ => None,
            })
        };
        // A centre's own circle first; then a face; then a circle the point only coincides with.
        let mut why = None;
        let mut axis = |own: bool| {
            round(own).find_map(|curve| match self.cylinders(curve) {
                Ok(walls) => Some(Ends::Axis(walls)),
                Err(status) => {
                    why.get_or_insert(status);
                    None
                }
            })
        };
        if let Some(found) = axis(true) {
            return Ok(found);
        }
        let square = Plane::from_normal(at, along).ok_or_else(no_place)?;
        let through = |curve: usize| match self.line(curve).map(|(a, b)| (self.world(a), self.world(b))) {
            Ok((Ok(a), Ok(b))) => polyline_distance(at, &[a, b]) <= AGREES * at.len().max(1.0),
            _ => false,
        };
        match self.flat(&square, through) {
            Ok(found) => Ok(found),
            Err(status) => axis(false).ok_or(why.unwrap_or(status)),
        }
    }

    /// The flat faces on the plane `square` that the lines `wanted` made.
    fn flat(&self, square: &Plane, wanted: impl Fn(usize) -> bool) -> std::result::Result<Ends<'_>, Status> {
        let on = |p: Vec3| square.height(p).abs() <= AGREES * p.len().max(1.0);
        let lines: Vec<usize> = (0..self.solved.sketch.curves.len())
            .filter(|l| wanted(*l) && !self.solved.sketch.curves.get(*l).is_none_or(|c| c.construction))
            .filter(|l| match self.line(*l).map(|(a, b)| (self.world(a), self.world(b))) {
                Ok((Ok(a), Ok(b))) => on(a) && on(b),
                _ => false,
            })
            .collect();
        if lines.is_empty() {
            return Err(no_place());
        }
        let made = self.made_by(|curve| lines.contains(&curve))?;
        let flat: Vec<&Wall> = made
            .into_iter()
            .filter(|w| match w.surface {
                Some(FaceSurface::Plane { normal, point }) => {
                    let (normal, within) = (Vec3::from(normal), AGREES * point.len().max(1.0));
                    [normal, -normal].iter().any(|n| square.matches_oriented_face(point, *n, SQUARE, within))
                }
                _ => false,
            })
            .collect();
        if flat.is_empty() {
            let ids = lines.iter().map(|l| format!("`{}`", self.id(*l))).collect::<Vec<_>>().join(", ");
            return Err(Status::Unmeasurable(format!("the face curve {ids} made is not flat and square to it (a tapered one is not)")));
        }
        Ok(Ends::Flat(flat))
    }

    /// A length from `from` to `to`, on the one body both are on. Two axes are as far apart as their
    /// centres, `(value, apart)`: a length along x or y alone isn't between them.
    fn between(&self, from: Ends<'_>, to: Ends<'_>, centres: Option<(f64, f64)>) -> std::result::Result<On, Status> {
        if let (Ends::Axis(_), Ends::Axis(_), Some((value, apart))) = (&from, &to, centres)
            && (value.abs() - apart).abs() > AGREES * apart.max(1.0)
        {
            let why = "it measures along one direction between two axes that are farther apart; only their whole distance is on the part";
            return Err(Status::Unmeasurable(why.into()));
        }
        let both: Vec<usize> = from.walls().iter().map(|w| w.body).filter(|b| to.walls().iter().any(|w| w.body == *b)).collect();
        if both.is_empty() {
            return Err(Status::Unmeasurable("its two ends are on different bodies".into()));
        }
        let body = self.one_body(both, from.walls())?;
        let end = |ends: &Ends<'_>| {
            let mut walls = ends.walls().iter().filter(|w| w.body == body).map(|w| self.named(w));
            match ends {
                Ends::Flat(_) => Some(End::Flat(walls.collect())),
                Ends::Axis(_) => walls.next().map(End::Axis),
            }
        };
        let (Some(from), Some(to)) = (end(&from), end(&to)) else { return Err(no_place()) };
        if from == to {
            return Err(Status::Unmeasurable("both its ends are on one face".into()));
        }
        Ok(On::Between(from, to))
    }

    /// The one body of `bodies`; several fit the dimension equally well, so none is chosen.
    fn one_body(&self, mut bodies: Vec<usize>, walls: &[&Wall]) -> std::result::Result<usize, Status> {
        bodies.sort_unstable();
        bodies.dedup();
        match bodies.as_slice() {
            [body] => Ok(*body),
            _ => Err(Status::Ambiguous(
                walls
                    .iter()
                    .filter_map(|w| Some(Candidate::Face { body: self.state.bodies.get(w.body)?.name.clone(), index: w.face }))
                    .take(MAX_CANDIDATES)
                    .collect(),
            )),
        }
    }

    /// The faces the curves `wanted` (by index) made. None left is lost, with the features that
    /// made them suppressed or failed when that is why.
    fn made_by(&self, wanted: impl Fn(usize) -> bool) -> std::result::Result<Vec<&Wall>, Status> {
        let ids: Vec<&str> = self.solved.sketch.curves.iter().enumerate().filter(|(i, _)| wanted(*i)).map(|(_, c)| c.id.as_str()).collect();
        let made: Vec<&Wall> = self.walls.iter().filter(|w| ids.contains(&w.curve.as_str())).collect();
        if made.is_empty() {
            let ids = ids.iter().map(|id| format!("`{id}`")).collect::<Vec<_>>().join(", ");
            return Err(gone(self.model, &self.users, format!("no face curve {ids} of sketch `{}` made is on the part now", self.solved.name)));
        }
        Ok(made)
    }

    fn named(&self, wall: &Wall) -> ModelFace {
        let (body, origin_feature, name) = self
            .state
            .bodies
            .get(wall.body)
            .map_or_else(Default::default, |b| (b.name.clone(), b.feature, naming::face_names(b).get(wall.face).cloned().unwrap_or_default()));
        ModelFace { body, origin_feature, name, path: Vec::new() }
    }

    fn id(&self, curve: usize) -> &str {
        self.solved.sketch.curves.get(curve).map_or("", |c| c.id.as_str())
    }

    /// The two ends of line `curve`, by index.
    fn line(&self, curve: usize) -> std::result::Result<(usize, usize), Status> {
        match self.solved.sketch.curves.get(curve).map(|c| &c.kind) {
            Some(CurveKind::Line { a, b }) => Ok((*a, *b)),
            _ => Err(no_place()),
        }
    }

    fn world(&self, p: usize) -> std::result::Result<Vec3, Status> {
        self.solved.sketch.point(p).map(|at| self.solved.plane.to_world(at)).ok_or_else(no_place)
    }

    /// How far apart sketch points `p` and `q` are.
    fn apart(&self, p: usize, q: usize) -> Option<f64> {
        let at = |i: usize| -> Option<Vec2> { self.solved.sketch.point(i) };
        Some(at(p)?.dist(at(q)?))
    }
}

/// What lies at one end of a length, on every body that has it.
enum Ends<'a> {
    Flat(Vec<&'a Wall>),
    Axis(Vec<&'a Wall>),
}

impl<'a> Ends<'a> {
    fn walls(&self) -> &[&'a Wall] {
        match self {
            Ends::Flat(walls) | Ends::Axis(walls) => walls,
        }
    }
}

/// A dimension to construction geometry, a sketch point or the sketch's own axes: on no face.
fn no_place() -> Status {
    Status::Unmeasurable("one of its ends is on no face its sketch made: a flat one square to it, or a circle's".into())
}

/// The sketch curve that made the face named `name`, when one of `users` made it from a curve: a
/// piece of such a face too, but no copy a pattern or mirror made of it.
fn curve_of(name: &str, users: &[FeatureId]) -> Option<String> {
    match FaceName::parse(name).ok()? {
        FaceName { base: Base::Made { feature, role: Role::Side { curve, .. } }, suffixes }
            if users.contains(&feature) && !suffixes.iter().any(|s| matches!(s, Suffix::Copy { .. })) =>
        {
            Some(curve)
        }
        _ => None,
    }
}
