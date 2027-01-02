//! What the properties commands take the moment of inertia about (`about`): a point, or a line
//! such as an edge, a round face's axis, a sketch line or a construction axis (#10998).
use std::sync::Arc;

use cad_geom::mass;
use cad_values::Vec3;
use serde_json::{Map, Value, json};
use solidcraft_doc::construct::{self, ConstructGeom, DatumItem, DatumRef, GeoRef};
use solidcraft_doc::{DocError, FeatureKind, Mat, ModelState, apply_point, apply_vector, mat_inverse, mat_mul};
use solidcraft_geom::inertia::{self, Tensor3};

use crate::cmd::construct::{GeoForm, GeoFormError, construction_feature, geo_form, is_model_axis, is_sketch_curve_ref, stored_axis_key};
use crate::params::{bad, vec3};
use crate::schema::component::{AboutAxis, InertiaAbout};
use crate::{Result, Session};

/// What `about` says when it is neither a point nor an object naming one or an axis.
const POINT: &str = "`about` must be a point [x, y, z] in mm";
const FORMS: &str = "`about` must be a point [x, y, z] in mm, {\"axis\": …} or {\"point\": …}";
const POINT_FORMS: &str = "`about.point` must be a vertex {\"vertex\": [x, y, z]}, a construction point {\"construct_point\": name} or its name, or a point [x, y, z] in mm";
const AXIS_FORMS: &str = "`about.axis` must be X, Y, Z, a construction axis, {\"origin\", \"dir\"}, {\"edge\": [x, y, z]}, {\"face\": [x, y, z]} or {\"sketch\", \"curve\"}";

/// `about` as given, before anything is looked up in the design.
#[derive(Debug)]
pub(crate) enum AboutForm<'a> {
    Point(Vec3),
    /// `{axis: …}`'s value, as [`crate::schema::types::PatternAxis`] takes it.
    Axis(&'a Value),
    PointRef(PointRef<'a>),
}

/// `{point: …}`'s value.
#[derive(Debug)]
pub(crate) enum PointRef<'a> {
    Fixed(Vec3),
    Vertex {
        at: Vec3,
        edges: Option<Vec<String>>,
        given: &'a Value,
    },
    /// A construction point's name or id, or a component origin's point (`o:2/origin/O`).
    Named(&'a str),
    Construction(u64),
    Datum(DatumRef),
}

/// Reads `about`: `None` when it asks for nothing.
pub(crate) fn about_form(v: &Value) -> std::result::Result<Option<AboutForm<'_>>, String> {
    if v.is_null() {
        return Ok(None);
    }
    if let Some(p) = vec3(v) {
        return Ok(Some(AboutForm::Point(p)));
    }
    let Value::Object(o) = v else { return Err(POINT.into()) };
    match one_of(o)? {
        ("axis", axis) => Ok(Some(AboutForm::Axis(axis))),
        (_, point) => point_ref(point).map(|p| Some(AboutForm::PointRef(p))),
    }
}

/// The one key of `about`'s object, `axis` or `point`, and its value.
fn one_of(o: &Map<String, Value>) -> std::result::Result<(&str, &Value), String> {
    let mut given = o.iter();
    match (given.next(), given.next()) {
        (Some((key, value)), None) if matches!(key.as_str(), "axis" | "point") => Ok((key, value)),
        (Some(_), Some(_)) if o.contains_key("axis") && o.contains_key("point") => Err("`about` takes `axis` or `point`, not both".into()),
        _ => Err(FORMS.into()),
    }
}

fn point_ref(v: &Value) -> std::result::Result<PointRef<'_>, String> {
    if let Some(p) = vec3(v) {
        return Ok(PointRef::Fixed(p));
    }
    if let Value::String(name) = v {
        return Ok(PointRef::Named(name));
    }
    match geo_form(v) {
        Ok(GeoForm::Vertex(at)) => Ok(PointRef::Vertex { at, edges: None, given: v }),
        Ok(GeoForm::Point(p)) => Ok(PointRef::Fixed(p)),
        Ok(GeoForm::ConstructPoint(name)) => Ok(PointRef::Named(name)),
        Ok(GeoForm::Saved(saved)) => match saved {
            GeoRef::Vertex { at, edges } => Ok(PointRef::Vertex { at, edges, given: v }),
            GeoRef::Point { p } => Ok(PointRef::Fixed(p)),
            GeoRef::Origin => Ok(PointRef::Fixed(Vec3::ZERO)),
            GeoRef::ConstructPoint { feature } => Ok(PointRef::Construction(feature.0)),
            GeoRef::Datum { datum } if datum.item == DatumItem::O => Ok(PointRef::Datum(datum)),
            _ => Err(POINT_FORMS.into()),
        },
        Err(GeoFormError::Saved(why)) => Err(format!("`about.point`: {why}")),
        _ => Err(POINT_FORMS.into()),
    }
}

/// What `about` asks for, found in the design: in mm, in world coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum About {
    Point(Vec3),
    /// A line through `origin` along the unit vector `direction`.
    Axis {
        origin: Vec3,
        direction: Vec3,
    },
}

impl About {
    /// The point or line `about` in `p` names, where the properties commands measure the bodies
    /// of the placement `path` (empty: the whole design). An error says why there is none: a pick
    /// whose edge or vertex is gone is never read as another one near it.
    pub(super) fn read(s: &Session, p: &Value, path: &[u64], cmd: &str) -> Result<Option<About>> {
        let Some(form) = p.get("about").map(about_form).transpose().map_err(|why| bad(cmd, why))?.flatten() else { return Ok(None) };
        let place = Place { s, path, cmd };
        Ok(Some(match form {
            AboutForm::Point(at) => About::Point(at),
            AboutForm::PointRef(point) => About::Point(place.point(point)?),
            AboutForm::Axis(axis) => {
                let (origin, direction) = place.axis(axis)?;
                About::Axis { origin, direction }
            }
        }))
    }

    /// The reply for a total mass of `mass` grams, its centre and its inertia about that centre;
    /// `None` when a body's inertia is unknown, which leaves this one unknown too.
    pub(super) fn reply(self, total: Option<(Vec3, Tensor3)>, mass: f64) -> InertiaAbout {
        match self {
            About::Point(point) => InertiaAbout::Point {
                point,
                inertia_g_mm2: total
                    .map(|(centre, own)| inertia::shifted(&own, mass, point - centre))
                    .filter(|i| i.iter().flatten().all(|x| x.is_finite())),
            },
            About::Axis { origin, direction } => {
                let moment = total.and_then(|(centre, own)| mass::moment_about_line(&own, mass, centre, origin, direction));
                InertiaAbout::Axis {
                    axis: AboutAxis { origin, direction },
                    moment_g_mm2: moment,
                    radius_of_gyration_mm: moment.and_then(|moment| mass::radius_of_gyration(moment, mass)),
                }
            }
        }
    }
}

/// Finds what `about` names in the design placed as the properties commands measure it.
struct Place<'a> {
    s: &'a Session,
    /// The placement measured: occurrence ids from the top of the design.
    path: &'a [u64],
    cmd: &'a str,
}

impl Place<'_> {
    fn refuse(&self, why: impl std::fmt::Display) -> crate::EngineError {
        bad(self.cmd, format!("`about`: {why}"))
    }

    /// A pick that finds nothing any more, in words that fit a measurement: no feature holds it.
    fn lost(&self, e: DocError, what: &str) -> crate::EngineError {
        match e {
            DocError::Reselect { .. } => self.refuse(format_args!("the {what} picked is no longer there: pick it again")),
            e => self.refuse(e),
        }
    }

    /// The bodies, sketches and construction geometry where the design has them, with the moves not
    /// captured yet and without what only the view shows (an exploded view, a dragged joint, a
    /// previewed motion), as the bodies are measured.
    fn world(&self) -> Result<Arc<ModelState>> {
        let s = self.s;
        let moves = s.uncaptured_moves();
        if s.drag_moves().is_empty() && s.pending_poses.is_none() && moves.len() == s.pending_moves.len() {
            return s.world_state();
        }
        let mut placed = solidcraft_doc::PlacedBodies::default();
        let world = solidcraft_doc::world_state_moved_reusing_keeping_forms(&s.doc, &s.model.state(), &moves, &mut placed);
        s.authored_sketches_with(world.map_err(|e| self.refuse(e))?, &moves).map(Arc::new)
    }

    /// The move from `drawn`, the placement of `component` that [`Place::world`] has its sketches
    /// or its construction geometry at, to the placement measured. `None` where they stay as they
    /// are drawn: that is the placement measured, or it is not one of `component` nor inside one.
    fn moved_from_drawn(&self, component: u64, drawn: &[u64]) -> Option<Mat> {
        let moves = self.s.uncaptured_moves();
        let world = |path: &[u64]| self.s.occurrence_placement_with(path, &moves).ok().filter(|p| p.component == component).map(|p| p.world);
        let (path, measured) = (1..=self.path.len()).filter_map(|n| self.path.get(..n)).find_map(|path| Some((path, world(path)?)))?;
        if path == drawn {
            return None;
        }
        Some(mat_mul(&measured, &mat_inverse(&world(drawn)?)?))
    }

    /// The component of the sketch or construction feature `feature`; 0 for the design's own.
    fn component_of(&self, feature: u64) -> u64 {
        self.s.doc.feature(feature).map_or(0, |f| f.component)
    }

    /// [`Place::world`] for a pick on the model, and whether the placement it was made on is known. Every
    /// placement of a part has the same edges and faces. `path`, the occurrence ids of one, tells it from the
    /// others for good, and only its bodies are looked at: a name such as `Block (Block:2)` can be another
    /// placement's once one was deleted, an id can't.
    fn picked_placement(&self, pick: &Value) -> Result<(Arc<ModelState>, bool)> {
        let world = self.world()?;
        let Some(path) = pick.get("path").filter(|v| !v.is_null()) else { return Ok((world, false)) };
        let path = super::path_ids(path).map_err(|why| self.refuse(why))?;
        let placed = self.s.doc.body_frames(&self.s.model.state());
        let names: std::collections::HashSet<String> = placed.into_iter().filter(|(_, _, at, _)| *at == path).map(|(name, ..)| name).collect();
        let mut only = (*world).clone();
        only.bodies.retain(|b| names.contains(&b.name));
        if only.bodies.is_empty() {
            return Err(self.refuse("the placement picked is no longer there: pick it again"));
        }
        Ok((Arc::new(only), true))
    }

    /// [`Place::picked_placement`]; with `body` in the pick, that body alone. Without `path` only the body's
    /// own name in the view (`Block (Block:2)`) says which placement was picked where two of them touch.
    fn picked_on(&self, pick: &Value) -> Result<(Arc<ModelState>, bool)> {
        let (world, placement_known) = self.picked_placement(pick)?;
        let Some(body) = pick.get("body").filter(|v| !v.is_null()) else { return Ok((world, placement_known)) };
        let name = body.as_str().ok_or_else(|| self.refuse("`body` must be a body's name"))?;
        if world.body(name).is_none() {
            // The placement picked can have other names since.
            return if placement_known { Ok((world, true)) } else { Err(self.refuse(format_args!("no body `{name}`"))) };
        }
        let mut only = (*world).clone();
        only.bodies.retain(|b| b.name == name);
        Ok((Arc::new(only), placement_known))
    }

    fn point(&self, point: PointRef<'_>) -> Result<Vec3> {
        match point {
            PointRef::Fixed(p) => Ok(p),
            PointRef::Vertex { at, edges, given } => {
                let (placed, placement_known) = self.picked_on(given)?;
                construct::measured_vertex(&self.s.doc, &placed, at, edges.as_deref(), placement_known).map_err(|e| self.lost(e, "vertex"))
            }
            PointRef::Construction(feature) => self.construction_point(feature),
            PointRef::Datum(datum) => self.origin_point(&datum),
            PointRef::Named(name) => {
                let found = construction_feature(self.s, name, "construction point", self.cmd)?;
                if let Some(f) = found.filter(|f| matches!(f.kind, FeatureKind::ConstructionPoint { .. })) {
                    return self.construction_point(f.id);
                }
                match crate::origins::datum(name).filter(|d| d.item == DatumItem::O) {
                    Some(datum) => self.origin_point(&datum),
                    None => Err(self.refuse(format_args!("no construction point `{name}`"))),
                }
            }
        }
    }

    fn construction_point(&self, feature: u64) -> Result<Vec3> {
        match self.construction(feature)? {
            ConstructGeom::Point(p) => Ok(p),
            _ => Err(self.refuse(format_args!("`{}` is not a construction point", self.s.doc.feature_label(feature)))),
        }
    }

    fn origin_point(&self, datum: &DatumRef) -> Result<Vec3> {
        match self.origin(datum)? {
            ConstructGeom::Point(p) => Ok(p),
            _ => Err(bad(self.cmd, POINT_FORMS)),
        }
    }

    /// The line `axis` names: an edge or round face of the model, X, Y, Z, a construction axis,
    /// a component's origin axis, a sketch line or `{origin?, dir}`.
    fn axis(&self, axis: &Value) -> Result<(Vec3, Vec3)> {
        if is_model_axis(axis) {
            let (pick, what) = match geo_form(axis) {
                Ok(GeoForm::Edge(at)) => (GeoRef::Edge { at, name: None }, "edge"),
                Ok(GeoForm::Face(at)) => (GeoRef::Face { at, name: None, body: None }, "face"),
                Ok(GeoForm::Saved(saved @ GeoRef::Edge { .. })) => (saved, "edge"),
                Ok(GeoForm::Saved(saved @ GeoRef::Face { .. })) => (saved, "face"),
                Err(GeoFormError::Saved(why)) => return Err(self.refuse(why)),
                _ => return Err(self.refuse(construct::MODEL_AXIS_REFS)),
            };
            // A face kept by its name is looked for on the body it was saved on first, then on the one
            // that has it now: that body may have another name since, or be joined to another.
            let by_name = matches!(pick, GeoRef::Face { name: Some(_), .. });
            let (placed, placement_known) = if by_name { self.picked_placement(axis)? } else { self.picked_on(axis)? };
            return construct::measured_axis(&self.s.doc, &placed, &pick, placement_known).map_err(|e| self.lost(e, what));
        }
        if let Some(name) = stored_axis_key(axis).as_deref().or_else(|| axis.as_str()) {
            return self.named_axis(name);
        }
        if is_sketch_curve_ref(axis) {
            let line = super::super::construct::geo(self.s, Some(axis), self.cmd, "about")?;
            let (origin, direction) =
                construct::measured_axis(&self.s.doc, &*self.world()?, &line, false).map_err(|e| self.lost(e, "sketch line"))?;
            let GeoRef::SketchCurve { sketch, curve } = line else { return Ok((origin, direction)) };
            // A 3D line kept in the design's coordinates, as older designs have them, is in no
            // placement: it stays where it is whichever one is measured.
            let in_world = |w: &solidcraft_doc::sketch::Wire| w.id == curve && w.space == solidcraft_doc::sketch::WireSpace::World;
            if super::super::sketch_store::read(&self.s.doc, sketch).is_ok_and(|sk| sk.wires.iter().any(in_world)) {
                return Ok((origin, direction));
            }
            let component = self.component_of(sketch);
            return Ok(match self.moved_from_drawn(component, &self.s.feature_path(component)) {
                Some(m) => (apply_point(&m, origin), construct::canonical_dir(apply_vector(&m, direction))),
                None => (origin, direction),
            });
        }
        if !axis.is_object() {
            return Err(bad(self.cmd, AXIS_FORMS));
        }
        let (origin, direction, ..) = super::super::features::axis_line_exprs(self.s, &json!({ "axis": axis }), self.cmd)?;
        Ok((self.s.doc.eval_point(&origin).map_err(|e| self.refuse(e))?, direction))
    }

    /// X, Y and Z are the design's axes before a construction axis of that name, as for every
    /// command that takes an axis.
    fn named_axis(&self, name: &str) -> Result<(Vec3, Vec3)> {
        match name.trim().to_ascii_uppercase().as_str() {
            "X" => return Ok((Vec3::ZERO, Vec3::X)),
            "Y" => return Ok((Vec3::ZERO, Vec3::Y)),
            "Z" => return Ok((Vec3::ZERO, Vec3::Z)),
            _ => {}
        }
        let found = construction_feature(self.s, name, "construction axis", self.cmd)?;
        let geom = if let Some(f) = found.filter(|f| matches!(f.kind, FeatureKind::ConstructionAxis { .. })) {
            self.construction(f.id)?
        } else if let Some(datum) = crate::origins::datum(name) {
            self.origin(&datum)?
        } else {
            return Err(self.refuse(format_args!("no axis `{name}`")));
        };
        match geom {
            ConstructGeom::Axis { origin, dir } => Ok((origin, dir)),
            _ => Err(self.refuse(format_args!("`{name}` is not an axis"))),
        }
    }

    /// Construction geometry where its component stands now: at the placement measured, if that
    /// is one of the component's or inside one, else where the world state has it.
    fn construction(&self, feature: u64) -> Result<ConstructGeom> {
        let geom = self.world()?.construct.iter().find(|c| c.feature == feature).map(|c| c.geom.clone()).ok_or_else(|| {
            self.refuse(format_args!(
                "`{}` is not in the model now: it is suppressed, rolled back, failed or deleted",
                self.s.doc.feature_label(feature)
            ))
        })?;
        let component = self.component_of(feature);
        let moved = self.moved_from_drawn(component, &self.s.doc.first_placed_path(component));
        Ok(moved.map_or_else(|| geom.clone(), |m| geom.placed(&m)))
    }

    /// An origin item of the placement its key names, where that placement is measured.
    fn origin(&self, datum: &DatumRef) -> Result<ConstructGeom> {
        let geom = datum.item.geom();
        if datum.path.is_empty() {
            return Ok(geom);
        }
        let placement = self.s.occurrence_placement_with(&datum.path, &self.s.uncaptured_moves()).map_err(|e| self.refuse(e))?;
        Ok(geom.placed(&placement.world))
    }
}
