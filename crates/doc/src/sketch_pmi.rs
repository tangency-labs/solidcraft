//! A design's sketch dimensions that are part of its PMI (RFC 0025 §4.3, #39134): each one of an
//! ordinary sketch with a tolerance, or marked exact. A tolerance is typed once, where the size is;
//! the PMI list, its check and a STEP file read it here, with the faces of the part it is on.
//!
//! A dimension is put on faces its sketch's curves made, found by their persistent names
//! (`F2:side:c1`, and the pieces of one a later feature cut), and only where they are what it
//! measures: exact cylinders about its circle, or flat faces square to it through its ends, as far as
//! the body reaches. A side drawn in collinear lines is one face, which each of them made. A copy a
//! pattern or a mirror made isn't one of them, and neither is a face named only from its geometry. One
//! that isn't found, whose body a Move or an Align took away from its sketch, that several bodies fit,
//! or that its sketch isn't solved to, says why instead; it is never put on the nearest face.

use std::collections::BTreeMap;

use cad_geom::vec_geom::polyline_distance;
use cad_values::{Plane, Vec2, Vec3};
use solidcraft_geom::UnitVec3;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::{FaceSurface, face_surface, same_surface};
use solidcraft_sketch::{CONSISTENT, Constraint, ConstraintKind, CurveKind, DimFrame, DimensionRole, dim_frame, kind_residual, measure_dimension};

use crate::drawing::dimension::{MAX_CANDIDATES, gone};
use crate::history_names::Names;
use crate::model_ref::{Candidate, ModelFace, Status};
use crate::name_lookup::on_tolerance;
use crate::persistent_name::{Base, FaceName, FeatureId, Role, Suffix};
use crate::{Document, Feature, FeatureKind, Model, ModelBody, ModelState, SolvedSketch, naming, profile_selection_indices_lenient};

/// How far apart two places in the sketch may be and still be one, mm: well over what its solver
/// leaves between them. The same wherever the part lies.
const AGREES: f64 = 1e-6;
/// How far a line taken as square to the dimension may run along it, mm for each mm of its length.
/// The face it made is then compared as far as its body reaches.
const SKEW: f64 = 1e-6;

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

/// A face a sketch's curves made: one, however many of them made it.
struct Wall {
    /// Its body and itself, by index.
    body: usize,
    face: usize,
    /// The ids of the curves (several for a side drawn in collinear lines), and the feature that
    /// made the face from them.
    curves: Vec<String>,
    maker: u64,
    surface: Option<FaceSurface>,
}

impl Wall {
    /// Whether the curve `id` made it, alone or with others.
    fn made_by(&self, id: &str) -> bool {
        self.curves.iter().any(|curve| curve == id)
    }
}

/// A solved sketch and the faces of the model its curves made.
struct Made<'a> {
    doc: &'a Document,
    model: &'a Model,
    state: &'a ModelState,
    solved: &'a SolvedSketch,
    /// The features that name faces after the sketch's curves ([`profile_sketches`]).
    users: Vec<&'a Feature>,
    walls: Vec<Wall>,
}

impl<'a> Made<'a> {
    fn of(doc: &'a Document, model: &'a Model, state: &'a ModelState, solved: &'a SolvedSketch) -> Made<'a> {
        let profiles: BTreeMap<u64, Vec<u64>> =
            doc.features.iter().map(|f| (f.id, profile_sketches(&f.kind))).filter(|(_, of)| of.contains(&solved.feature)).collect();
        let users: Vec<&Feature> = doc.features.iter().filter(|f| profiles.contains_key(&f.id)).collect();
        let mut walls = Vec::new();
        for (body, b) in state.bodies.iter().enumerate().filter(|(_, b)| !users.is_empty() && !b.body.is_mesh()) {
            let names = naming::names(b);
            for face in 0..names.faces.len() {
                if let Some((maker, curves)) = curves_of(&names, face, &profiles, solved.feature) {
                    walls.push(Wall { body, face, curves, maker, surface: face_surface(&b.body, face) });
                }
            }
        }
        Made { doc, model, state, solved, users, walls }
    }

    /// What of the part dimension `c` of the sketch measures, or why that can't be told.
    fn on(&self, c: &Constraint) -> std::result::Result<On, Status> {
        if self.users.is_empty() {
            let used = self.doc.features.iter().any(|f| f.kind.input_sketches().contains(&self.solved.feature));
            return Err(Status::Unmeasurable(if used {
                "no face of the part is known to be made from its sketch's curves: a sweep's path or a guide rail makes none".into()
            } else {
                "no feature is made from its sketch yet, so it measures no face of the part".into()
            }));
        }
        self.solved_to(c)?;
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
                    let (start, end) = self.line_ends(l)?;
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

    /// Refuses a dimension the sketch doesn't have. A sketch that can't be solved keeps the geometry
    /// it had, and the part is made from that. Read from the geometry, not from the solve's report:
    /// that also names the dimensions in the conflict which still hold there.
    fn solved_to(&self, c: &Constraint) -> std::result::Result<(), Status> {
        let sketch = &self.solved.sketch;
        let off = if c.driven {
            // It constrains nothing, and says what it measured last.
            measure_dimension(sketch, &c.kind).zip(c.kind.value()).map_or(0.0, |(now, said)| (now - said).abs())
        } else {
            kind_residual(sketch, &c.kind)
        };
        if off <= CONSISTENT {
            return Ok(());
        }
        let report = &self.solved.report;
        let why = if report.keeps_orientation() {
            "a sketch group holds it, so the sketch is solved without it".to_owned()
        } else {
            report.failure(|failing| format!("its constraints conflict ({failing})"))
        };
        Err(Status::Failed(format!("sketch `{}` isn't solved to this dimension: {why}", self.solved.name)))
    }

    /// Whether `wall` lies on the surface `drawn`, by its body's own tolerance and as far as the
    /// body reaches.
    fn lies_on(&self, wall: &Wall, drawn: &FaceSurface) -> bool {
        let (Some(b), Some(surface)) = (self.state.bodies.get(wall.body), &wall.surface) else { return false };
        b.body.exact_bounds().is_ok_and(|reach| same_surface(surface, drawn, on_tolerance(b), &reach))
    }

    /// The cylinder circle or arc `curve` made, on one body.
    fn round(&self, curve: usize) -> std::result::Result<On, Status> {
        let found = self.cylinders(curve)?;
        let body = self.one_body(found.iter().map(|w| w.body).collect(), &found)?;
        Ok(On::Round(found.iter().filter(|w| w.body == body).map(|w| self.named(w)).collect::<std::result::Result<_, _>>()?))
    }

    /// The faces circle or arc `curve` made that are cylinders of its radius about its centre.
    fn cylinders(&self, curve: usize) -> std::result::Result<Vec<&Wall>, Status> {
        let sketch = &self.solved.sketch;
        let (Some(CurveKind::Circle { .. } | CurveKind::Arc { .. }), Some(centre), Some(radius)) =
            (sketch.curves.get(curve).map(|c| &c.kind), sketch.center(curve), sketch.radius(curve))
        else {
            return Err(Status::Unmeasurable("it measures no circle or arc".into()));
        };
        let axis = UnitVec3::from_unit(self.solved.plane.normal()).ok_or_else(no_place)?;
        let drawn = FaceSurface::Cylinder { origin: self.solved.plane.to_world(centre), axis, radius };
        let made = self.made_by(|c| c == curve)?;
        let round: Vec<&Wall> = made.iter().copied().filter(|w| self.lies_on(w, &drawn)).collect();
        if round.is_empty() {
            let cylinders = made.iter().copied().filter(|w| matches!(w.surface, Some(FaceSurface::Cylinder { .. })));
            let what = "is not a cylinder of the sketch's radius where the sketch has it (a tapered or moved one is not)";
            return Err(self.astray(cylinders, format!("the face curve `{}` made {what}", self.id(curve))));
        }
        Ok(round)
    }

    /// What of the part lies at sketch point `p`, for a length running `along` there: the axis of the
    /// circle it is the centre of, else, unless it is a construction point, the flat faces through it
    /// square to the length.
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
        // A construction point stands for itself, whatever it lies on.
        if sketch.points.get(p).is_some_and(|point| point.construction) {
            return Err(why.unwrap_or_else(no_place));
        }
        let square = Plane::from_normal(at, along).ok_or_else(no_place)?;
        let through = |curve: usize| self.line_ends(curve).is_ok_and(|(a, b)| polyline_distance(at, &[a, b]) <= AGREES);
        match self.flat(&square, through) {
            Ok(found) => Ok(found),
            Err(status) => axis(false).ok_or(why.unwrap_or(status)),
        }
    }

    /// The flat faces that the lines `wanted` made square to the normal of `square`, a plane through
    /// those lines.
    fn flat(&self, square: &Plane, wanted: impl Fn(usize) -> bool) -> std::result::Result<Ends<'_>, Status> {
        let drawn = |l: usize| self.solved.sketch.curves.get(l).is_some_and(|c| !c.construction && !c.centerline);
        let across = |l: usize| self.line_ends(l).is_ok_and(|(a, b)| (square.height(b) - square.height(a)).abs() <= SKEW * a.dist(b));
        let lines: Vec<usize> = (0..self.solved.sketch.curves.len()).filter(|l| wanted(*l) && drawn(*l) && across(*l)).collect();
        if lines.is_empty() {
            return Err(no_place());
        }
        let made = self.made_by(|curve| lines.contains(&curve))?;
        let normal = UnitVec3::from_unit(square.normal()).ok_or_else(no_place)?;
        // Compared with the plane square to the dimension through a line that made the face: one that
        // leans away from it up a tall part, or along a long side, isn't that plane.
        let is_drawn = |w: &Wall| {
            lines
                .iter()
                .filter(|l| w.made_by(self.id(**l)))
                .any(|l| self.line_ends(*l).is_ok_and(|(point, _)| self.lies_on(w, &FaceSurface::Plane { normal, point })))
        };
        let flat: Vec<&Wall> = made.iter().copied().filter(|w| is_drawn(w)).collect();
        if flat.is_empty() {
            let ids = lines.iter().map(|l| format!("`{}`", self.id(*l))).collect::<Vec<_>>().join(", ");
            let planes = made.iter().copied().filter(|w| matches!(w.surface, Some(FaceSurface::Plane { .. })));
            let what = "is not flat and square to it where the sketch has it (a tapered or moved one is not)";
            return Err(self.astray(planes, format!("the face curve {ids} made {what}")));
        }
        Ok(Ends::Flat(flat))
    }

    /// A length from `from` to `to`, on the one body both are on. Two axes are as far apart as their
    /// centres, `(value, apart)`: a length along x or y alone isn't between them.
    fn between(&self, from: Ends<'_>, to: Ends<'_>, centres: Option<(f64, f64)>) -> std::result::Result<On, Status> {
        if let (Ends::Axis(_), Ends::Axis(_), Some((value, apart))) = (&from, &to, centres)
            && (value.abs() - apart).abs() > AGREES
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
                Ends::Flat(_) => walls.collect::<std::result::Result<_, _>>().map(End::Flat),
                Ends::Axis(_) => walls.next().unwrap_or_else(|| Err(no_place())).map(End::Axis),
            }
        };
        let (from, to) = (end(&from)?, end(&to)?);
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
    /// can have made them suppressed or failed when that is why.
    fn made_by(&self, wanted: impl Fn(usize) -> bool) -> std::result::Result<Vec<&Wall>, Status> {
        let ids: Vec<&str> = self.solved.sketch.curves.iter().enumerate().filter(|(i, _)| wanted(*i)).map(|(_, c)| c.id.as_str()).collect();
        let made: Vec<&Wall> = self.walls.iter().filter(|w| ids.iter().any(|id| w.made_by(id))).collect();
        if made.is_empty() {
            let lost = ids.iter().map(|id| format!("`{id}`")).collect::<Vec<_>>().join(", ");
            let lost = format!("no face curve {lost} of sketch `{}` made is on the part now", self.solved.name);
            return Err(gone(self.model, &self.makers(&ids), lost));
        }
        Ok(made)
    }

    /// The features that can have made a face of one of the curves `ids`: not one built from other
    /// profiles of the sketch alone. All of them when none is known to take such a curve.
    fn makers(&self, ids: &[&str]) -> Vec<FeatureId> {
        let takes = |f: &Feature| {
            let sels = f.kind.profile_sels();
            let mut own = sels.iter().filter(|(sketch, _)| *sketch == self.solved.feature).peekable();
            own.peek().is_none()
                || own.any(|(_, sel)| {
                    // A selection that finds no profile now can have been of any.
                    let Ok((profiles, _)) = profile_selection_indices_lenient(self.solved, sel) else { return true };
                    let mut curves = profiles
                        .iter()
                        .filter_map(|i| self.solved.profiles.get(*i))
                        .flat_map(|p| p.outer_curves.iter().chain(p.hole_curves.iter().flatten()));
                    curves.any(|c| ids.contains(&c.as_str()))
                })
        };
        let makers: Vec<FeatureId> = self.users.iter().filter(|f| takes(f)).map(|f| FeatureId(f.id)).collect();
        if makers.is_empty() { self.users.iter().map(|f| FeatureId(f.id)).collect() } else { makers }
    }

    /// Why none of the faces `made` is where the sketch has it: the features that moved their body
    /// since, by name, else `what`.
    fn astray<'w>(&self, made: impl Iterator<Item = &'w Wall>, what: String) -> Status {
        let live = |f: &Feature| self.model.results.iter().any(|r| r.id == f.id && !r.skipped && r.error.is_none());
        let movers = |w: &Wall| -> Vec<String> {
            let Some(body) = self.state.bodies.get(w.body) else { return Vec::new() };
            let since = self.doc.features.iter().skip_while(|f| f.id != w.maker);
            since.filter(|f| moves(&f.kind, body) && live(f)).map(|f| format!("`{}`", f.name)).collect()
        };
        Status::Unmeasurable(match made.map(movers).find(|by| !by.is_empty()) {
            Some(by) => format!(
                "its body was moved away from sketch `{}` by {}, and a sketch dimension isn't put on a moved body's faces yet",
                self.solved.name,
                by.join(", ")
            ),
            None => what,
        })
    }

    /// `wall` by its persistent name, when that follows the model's history: a face named from its
    /// geometry can be another than the one the curve made.
    fn named(&self, wall: &Wall) -> std::result::Result<ModelFace, Status> {
        let b = self.state.bodies.get(wall.body).ok_or_else(no_place)?;
        let name = naming::face_names(b).get(wall.face).cloned().unwrap_or_default();
        if !naming::face_name_exact(b, wall.face) {
            let curves = wall.curves.iter().map(|id| format!("`{id}`")).collect::<Vec<_>>().join(", ");
            return Err(Status::Unmeasurable(format!(
                "the name of its face `{name}` is worked out from geometry, so whether curve {curves} made that face can't be told for certain"
            )));
        }
        Ok(ModelFace { body: b.name.clone(), origin_feature: b.feature, name, path: Vec::new() })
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

    /// Where line `curve` runs from and to.
    fn line_ends(&self, curve: usize) -> std::result::Result<(Vec3, Vec3), Status> {
        let (a, b) = self.line(curve)?;
        Ok((self.world(a)?, self.world(b)?))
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

/// Whether a feature `kind` moves `body` in place, by its name or by the feature that made it.
fn moves(kind: &FeatureKind, body: &ModelBody) -> bool {
    match kind {
        FeatureKind::Move { bodies, body_features, copy: false, .. } | FeatureKind::Align { bodies, body_features, .. } => {
            bodies.iter().any(|b| b.0 == body.name) || body_features.iter().any(|f| f.0 == body.feature)
        }
        _ => false,
    }
}

/// The sketches whose curves the sides of a feature `kind` are named after, by the number of the
/// profile in such a name ([`Role::Side`]): the sections of a loft, one sketch for any other. The
/// sketch of a path or a rail isn't among them, though its curves can have the same ids. Empty for a
/// feature of several sketches that isn't known to name its sides after one of them.
fn profile_sketches(kind: &FeatureKind) -> Vec<u64> {
    match kind {
        FeatureKind::Loft { sections, .. } => loft_profiles(sections.iter().map(|s| (s.sketch.0, s.point.is_some()))),
        FeatureKind::SurfaceLoft { sections, .. } => loft_profiles(sections.iter().map(|s| (s.sketch.0, s.point.is_some()))),
        FeatureKind::SurfaceSweep { sketch, .. } => vec![sketch.0],
        _ => match kind.constructor_profile_sketch() {
            Some(sketch) => vec![sketch],
            None => {
                let mut all = kind.input_sketches();
                all.sort_unstable();
                all.dedup();
                if all.len() == 1 { all } else { Vec::new() }
            }
        },
    }
}

/// The sketches a loft's `sections` (each its sketch, and whether it is a point) name its sides
/// after. One that closes to a point names them after the section farthest from the point, which
/// comes first here.
fn loft_profiles(sections: impl Iterator<Item = (u64, bool)>) -> Vec<u64> {
    let sections: Vec<(u64, bool)> = sections.collect();
    let mut drawn: Vec<u64> = sections.iter().filter(|(_, point)| !point).map(|(sketch, _)| *sketch).collect();
    if sections.first().is_some_and(|(_, point)| *point) {
        drawn.reverse();
    }
    drawn
}

/// The curves of sketch `sketch` that made face `face` of `names`, after the feature that made it
/// from them: one of `profiles`, each with its [`profile_sketches`]. They are the curves that feature
/// named the face after, one for a plain side, several for one drawn in collinear lines or run between
/// a loft's sections. Its other names don't say that a curve of the sketch made it: the cap a push
/// left has those of the face that was pushed, and an alias is the name of a face joined into this one.
fn curves_of(names: &Names, face: usize, profiles: &BTreeMap<u64, Vec<u64>>, sketch: u64) -> Option<(u64, Vec<String>)> {
    let name = names.faces.get(face)?;
    let (maker, ..) = side_of(name)?;
    let of = profiles.get(&maker.0)?;
    let mut curves = Vec::new();
    for (by, profile, curve) in
        std::iter::once(name).chain(names.info.get(face).into_iter().flat_map(|info| &info.synonyms)).filter_map(|n| side_of(n))
    {
        let drawn_in = usize::try_from(profile.unwrap_or(0)).ok().and_then(|k| of.get(k));
        if by == maker && drawn_in == Some(&sketch) && !curves.contains(&curve) {
            curves.push(curve);
        }
    }
    (!curves.is_empty()).then_some((maker.0, curves))
}

/// The feature, its profile and the curve of it that made the face named `name`: a piece of such a
/// face too, but no copy a pattern or mirror made of it.
fn side_of(name: &str) -> Option<(FeatureId, Option<u32>, String)> {
    match FaceName::parse(name).ok()? {
        FaceName { base: Base::Made { feature, role: Role::Side { profile, curve } }, suffixes }
            if !suffixes.iter().any(|s| matches!(s, Suffix::Copy { .. })) =>
        {
            Some((feature, profile, curve))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A loft to a point names its sides after the section farthest from the point, so that one is
    /// profile 0 whichever end the point is at (#26416).
    #[test]
    fn a_loft_to_a_point_has_the_section_farthest_from_it_as_its_first_profile() {
        let (tip, mid, base) = ((1, true), (2, false), (3, false));
        assert_eq!(loft_profiles([tip, mid, base].into_iter()), [3, 2]);
        assert_eq!(loft_profiles([base, mid, tip].into_iter()), [3, 2]);
        assert_eq!(loft_profiles([mid, base].into_iter()), [2, 3], "without a point, the order drawn");
    }
}
