//! Named points and datums publish their coordinates to expressions (#34665): a sketch point
//! the user named `mount`, or a construction point whose name is a parameter name, is read as
//! `mount.x`, `mount.y` and `mount.z` anywhere in the design, in the frame of the part it is
//! drawn in. The values come from the timeline as a named driven dimension's do
//! ([`crate::DrivenParam`]): only the features after the sketch or the construction point (and the
//! assembly's joints, solved after every feature) may read them.

use std::collections::BTreeMap;

use cad_values::Vec3;

use crate::eval::ModelState;
use crate::expr::{self, Value};
use crate::{DocError, Document, FeatureKind, Result};

/// One named point or datum of the design, in timeline order.
#[derive(Clone, Debug, PartialEq)]
pub struct PublishedPoint {
    /// The name its coordinates are read by (`mount`).
    pub name: String,
    pub feature_index: usize,
    pub feature_id: u64,
    pub feature_name: String,
    /// The sketch point's id (`p3`), or `None` for a construction point or a linked design's.
    pub point_id: Option<String>,
    /// A linked design's point (`head::mount`): where the link last read it, which is its value
    /// from the link's Import feature on.
    pub linked: Option<[f64; 3]>,
}

impl Document {
    /// Every named point and datum, in timeline order: named sketch points, then each
    /// construction point whose feature name is a parameter name (`mount`, not `Point 1`) and no
    /// other construction point's. Two components may each hold a point of the same name
    /// (#11258); neither publishes then, so `P.x` never reads the wrong one. Nor does a construction
    /// point whose `z` would be the name of a parameter (`hole.z` in a group `hole`): the parameter
    /// keeps its name.
    pub fn published_points(&self) -> Vec<PublishedPoint> {
        let mut out = Vec::new();
        for (feature_index, f) in self.features.iter().enumerate() {
            match &f.kind {
                FeatureKind::Sketch { sketch, .. } => {
                    for (i, name) in sketch.named_points() {
                        out.push(PublishedPoint {
                            name: name.to_string(),
                            feature_index,
                            feature_id: f.id,
                            feature_name: f.name.clone(),
                            point_id: sketch.points.get(i).map(|p| p.id.clone()),
                            linked: None,
                        });
                    }
                }
                FeatureKind::ConstructionPoint { .. } if self.construction_name_publishes(&f.name) => out.push(PublishedPoint {
                    name: f.name.clone(),
                    feature_index,
                    feature_id: f.id,
                    feature_name: f.name.clone(),
                    point_id: None,
                    linked: None,
                }),
                _ => {}
            }
        }
        // A linked design's points, under its component's name (`head::mount`), from its Import.
        for (component, link) in &self.links {
            if link.points.is_empty() {
                continue;
            }
            let Some(alias) = self.link_alias(*component) else { continue };
            let Some(feature_index) = self.features.iter().position(|f| f.id == link.feature) else { continue };
            let feature_name = self.features.get(feature_index).map(|f| f.name.clone()).unwrap_or_default();
            for (name, place) in &link.points {
                out.push(PublishedPoint {
                    name: format!("{alias}::{name}"),
                    feature_index,
                    feature_id: link.feature,
                    feature_name: feature_name.clone(),
                    point_id: None,
                    linked: Some(*place),
                });
            }
        }
        out
    }

    /// The name expressions read the linked component `component`'s points under (`head` in
    /// `head::mount.x`): its own name, when that is a parameter name.
    pub fn link_alias(&self, component: u64) -> Option<&str> {
        self.components.iter().find(|c| c.id == component).map(|c| c.name.as_str()).filter(|n| names_link(n))
    }

    /// Where the named point or datum `p` is in its part, when the design alone says so (a
    /// sketch on an origin plane or a plane of numbers, a construction point at numbers): the
    /// place its coordinates have until the design is evaluated. `None` when only an evaluation
    /// can find it (a sketch on a face, a point on an edge).
    pub(crate) fn stored_place(&self, p: &PublishedPoint) -> Option<Vec3> {
        if let Some([x, y, z]) = p.linked {
            return Some(Vec3::new(x, y, z));
        }
        let f = self.features.get(p.feature_index)?;
        match &f.kind {
            FeatureKind::Sketch { sketch, plane } => {
                let plane = match plane {
                    crate::PlaneRef::Origin { name } => cad_values::Plane::named(name)?,
                    crate::PlaneRef::Custom { plane } => *plane,
                    _ => return None,
                };
                let at = sketch.point_by_ref(p.point_id.as_deref()?)?.pos;
                Some(cad_geom::sketch::plane_to_world(&plane, at))
            }
            FeatureKind::ConstructionPoint { def: crate::construct::PointDef::At { point: crate::construct::GeoRef::Point { p } } } => Some(*p),
            _ => None,
        }
    }

    /// Whether the design has a named point or datum.
    pub fn has_published_points(&self) -> bool {
        self.features.iter().any(|f| match &f.kind {
            FeatureKind::Sketch { sketch, .. } => sketch.named_points().next().is_some(),
            FeatureKind::ConstructionPoint { .. } => self.construction_name_publishes(&f.name),
            _ => false,
        }) || self.links.values().any(|l| !l.points.is_empty())
    }

    /// Whether the construction point called `name` publishes its coordinates in this design.
    fn construction_name_publishes(&self, name: &str) -> bool {
        publishes(name) && self.construction_points_named(name) == 1 && !self.has_z_parameter(name)
    }

    /// Whether a parameter has the name a point `name` would publish its `z` under.
    fn has_z_parameter(&self, name: &str) -> bool {
        let z = format!("{name}.z");
        self.param(&z).is_some() || self.text_param(&z).is_some()
    }

    /// How many construction points, in any component, are called `name`.
    fn construction_points_named(&self, name: &str) -> usize {
        self.features.iter().filter(|f| matches!(f.kind, FeatureKind::ConstructionPoint { .. }) && f.name == name).count()
    }

    /// Why `name` cannot name the point `point` of the sketch `sketch_id`: not a parameter name,
    /// another point's or datum's already, or the id of a point or curve of a sketch (which a
    /// sketch point's expression reads as that point).
    pub fn point_name_problem(&self, sketch_id: u64, point: &str, name: &str) -> Option<String> {
        if let Some(why) = Self::param_name_problem(name) {
            return Some(why.replace("parameter name", "point name"));
        }
        let taken =
            self.published_points().into_iter().any(|p| p.name == name && !(p.feature_id == sketch_id && p.point_id.as_deref() == Some(point)));
        if taken || (publishes(name) && self.construction_points_named(name) > 0) {
            return Some(format!("there is already a point or datum named `{name}`"));
        }
        if self.has_z_parameter(name) {
            return Some(format!("there is already a parameter `{name}.z`, so a point can't be named `{name}`: its coordinate would have that name"));
        }
        let is_id = self.features.iter().any(|f| match &f.kind {
            FeatureKind::Sketch { sketch, .. } => sketch.points.iter().any(|p| p.id == name) || sketch.curves.iter().any(|c| c.id == name),
            _ => false,
        });
        if is_id {
            return Some(format!("`{name}` is the id of a sketch point or curve, so it cannot be a point name"));
        }
        None
    }

    /// Why the named point `old` can't lose its name: expressions read its coordinates, and
    /// would be left reading nothing. A name stays until they read another.
    fn point_read_problem(&self, old: &str) -> Option<String> {
        let list = self.coordinates_read(old)?;
        Some(format!("point `{old}` is read as {list}: change the expressions that read it before renaming it or taking its name away"))
    }

    /// The coordinates of the point `name` that anything in the design reads, listed for a message
    /// (`` `hole.x`, `hole.z` ``). `None` when nothing reads the point.
    fn coordinates_read(&self, name: &str) -> Option<String> {
        let used = self.referenced_names();
        let read: Vec<String> = expr::coordinate_names(name)
            .into_iter()
            // `referenced_names` leaves out what no parameter is pruned for: a sketch pattern, a
            // component's move, a sheet metal rule.
            .filter(|n| used.contains(n) || !self.param_users(n).is_empty())
            .map(|n| format!("`{n}`"))
            .collect();
        (!read.is_empty()).then(|| read.join(", "))
    }

    /// The construction point that publishes `name` as its `z` (`hole` for `hole.z`), the one
    /// coordinate that can be a parameter's name too (`z` in a group `hole`).
    fn construction_point_of_z<'a>(&self, name: &'a str) -> Option<&'a str> {
        let (point, member) = expr::split_coordinate(name)?;
        (member == "z" && self.construction_name_publishes(point)).then_some(point)
    }

    /// Whether `name` is only the `z` of a construction point that nothing reads: a new parameter
    /// may take it, and the point then publishes nothing, as when the parameter came first (#34665).
    pub fn coordinate_gives_way(&self, name: &str) -> bool {
        self.construction_point_of_z(name).is_some_and(|point| self.coordinates_read(point).is_none())
    }

    /// Why no parameter can be called `name`: it is the `z` of a construction point whose
    /// coordinates expressions read. `None` when it is no such coordinate.
    pub fn coordinate_name_problem(&self, name: &str) -> Option<String> {
        let point = self.construction_point_of_z(name)?;
        let list = self.coordinates_read(point)?;
        Some(format!(
            "`{name}` is a coordinate of the construction point `{point}`, which is read as {list}: change the expressions that read the point, or choose another name"
        ))
    }

    /// Why the construction point `feature` can't be renamed to `new` (#34665): its present name
    /// publishes coordinates that expressions read, or `new` would publish coordinates under a
    /// name another named point or datum has. `None` for any other feature.
    pub fn construction_point_rename_problem(&self, feature: u64, new: &str) -> Option<String> {
        let f = self.feature(feature)?;
        if !matches!(f.kind, FeatureKind::ConstructionPoint { .. }) || f.name == new {
            return None;
        }
        if publishes(&f.name)
            && let Some(why) = self.point_read_problem(&f.name)
        {
            return Some(why);
        }
        self.construction_point_name_clash(new, Some(feature))
    }

    /// Why a construction point called `name` would make its coordinates ambiguous: a named sketch
    /// point or a linked design's point publishes coordinates by that name, or another
    /// construction point (`except` aside) does and expressions read them. Another component's
    /// construction point of that name that nothing reads is no clash (#11258): neither publishes
    /// then. Only a name that publishes ([`publishes`]) can clash.
    pub fn construction_point_name_clash(&self, name: &str, except: Option<u64>) -> Option<String> {
        if !publishes(name) {
            return None;
        }
        let why = || format!("there is already a point or datum named `{name}`, whose coordinates expressions read as `{name}.x`");
        if self.published_points().iter().any(|p| p.name == name && p.point_id.is_some()) {
            return Some(why());
        }
        let other = self.published_points().into_iter().any(|p| p.name == name && p.point_id.is_none() && Some(p.feature_id) != except);
        if other && self.point_read_problem(name).is_some() {
            return Some(format!("{}, and expressions read them", why()));
        }
        None
    }

    /// Give the point `point` (an id such as `p3` or `l1.end`) of the sketch `sketch_id` a name
    /// its coordinates are read by (`mount.x`), or take its name away (`None`).
    pub fn set_point_name(&mut self, sketch_id: u64, point: &str, name: Option<&str>) -> Result<()> {
        let name = name.map(str::trim).filter(|n| !n.is_empty());
        let sk = self.sketch(sketch_id)?;
        let index = sk.resolve_point(point).ok_or_else(|| DocError::Unknown(format!("sketch point `{point}`")))?;
        let id = sk.points.get(index).map(|p| p.id.clone()).unwrap_or_default();
        if id == "origin" {
            return Err(DocError::Invalid("the sketch origin cannot be given a name: name a point of the sketch".into()));
        }
        if let Some(n) = name
            && let Some(why) = self.point_name_problem(sketch_id, &id, n)
        {
            return Err(DocError::Invalid(why));
        }
        if let Some(old) = sk.point_name(index)
            && name != Some(old)
            && let Some(why) = self.point_read_problem(old)
        {
            return Err(DocError::Invalid(why));
        }
        let mut next = self.clone();
        next.sketch_mut(sketch_id)?.name_point(index, name);
        next.check_driven_timeline()?;
        *self = next;
        Ok(())
    }
}

impl Document {
    /// Why the linked component `component` can't be renamed to `new` (#34665): expressions read
    /// its design's points under its present name (`head::mount.z`), or read another linked
    /// component's under `new`. `None` for a component that is no link.
    pub fn link_rename_problem(&self, component: u64, new: &str) -> Option<String> {
        if !self.links.contains_key(&component) {
            return None;
        }
        let old = self.link_alias(component);
        if old == Some(new) {
            return None;
        }
        let used = self.referenced_names();
        let read_under = |alias: &str| -> Vec<String> {
            let prefix = format!("{alias}::");
            let mut read: Vec<String> = used.iter().filter(|n| n.starts_with(&prefix)).cloned().collect();
            read.sort();
            read
        };
        let listed = |read: &[String]| {
            let mut users: Vec<String> = read.iter().flat_map(|n| self.param_users(n)).map(|u| u.describe()).collect();
            users.sort();
            users.dedup();
            let names = read.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ");
            if users.is_empty() { names } else { format!("{names} (by {})", users.join(", ")) }
        };
        if let Some(old) = old {
            let read = read_under(old);
            if !read.is_empty() {
                return Some(format!(
                    "the points of the linked design `{old}` are read as {}: change what reads them before renaming it",
                    listed(&read)
                ));
            }
        }
        let taken = self.links.keys().any(|&c| c != component && self.link_alias(c) == Some(new));
        let read = if taken { read_under(new) } else { Vec::new() };
        (!read.is_empty()).then(|| format!("another linked design is called `{new}`, and its points are read as {}", listed(&read)))
    }

    /// The points of the linked component `component`'s design that this design's expressions
    /// read (`head::mount.x` reads `mount`) and the link no longer has (#34665): a design relinked
    /// to one without such a point, or one whose point was renamed. Each once, sorted.
    pub fn missing_linked_points(&self, component: u64) -> Vec<String> {
        let (Some(alias), Some(link)) = (self.link_alias(component), self.links.get(&component)) else { return Vec::new() };
        let prefix = format!("{alias}::");
        let mut out: Vec<String> = self
            .referenced_names()
            .into_iter()
            .filter_map(|n| {
                let (point, member) = expr::split_coordinate(&n)?;
                let inner = point.strip_prefix(&prefix)?;
                (expr::COORDINATES.contains(&member) && !link.points.contains_key(inner)).then(|| inner.to_string())
            })
            .collect();
        out.sort();
        out.dedup();
        out
    }
}

/// The end of the error of a coordinate whose point only an evaluation can place: a parameter
/// reading it is taken, and is worked out once the design is evaluated.
pub const KNOWN_ONCE_EVALUATED: &str = "is known once the design is evaluated";

/// Whether a construction point named `name` publishes its coordinates: the user named it, with a
/// parameter name. A name the design gave it (`Point1`) publishes nothing, so a construction
/// point no expression reads costs nothing and adds no rows to Parameters.
pub(crate) fn publishes(name: &str) -> bool {
    let given = name.strip_prefix("Point").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    !given && Document::param_name_problem(name).is_none()
}

/// Whether a linked component named `name` publishes its design's points under that name.
fn names_link(name: &str) -> bool {
    Document::param_name_problem(name).is_none()
}

/// The coordinates of each named point and datum evaluated so far in `st`, by published name
/// (`mount.x`), in the frame of the part each is drawn in.
pub(crate) fn coordinates(st: &ModelState) -> BTreeMap<String, Value> {
    let mut out = BTreeMap::new();
    let mut put = |name: &str, p: Vec3| {
        if [p.x, p.y, p.z].iter().all(|c| c.is_finite()) {
            for (n, c) in expr::coordinate_names(name).into_iter().zip([p.x, p.y, p.z]) {
                out.insert(n, Value::length(c));
            }
        }
    };
    for ss in &st.sketches {
        for (i, name) in ss.sketch.named_points() {
            let Some(at) = ss.sketch.points.get(i).map(|p| p.pos) else { continue };
            put(name, cad_geom::sketch::plane_to_world(&ss.plane, at));
        }
    }
    for c in &st.construct {
        if let crate::construct::ConstructGeom::Point(p) = c.geom
            && publishes(&c.name)
        {
            put(&c.name, p);
        }
    }
    out
}
