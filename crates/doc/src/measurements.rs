//! Kept measurements (#39287): what was measured, not the number, so a value can never be out of
//! date. Each names its faces, edges or bodies the way a review markup does (the body, the feature
//! that made it, the lasting name and the point picked) and, in an assembly, which placement of
//! the body. `measurement.list` finds them in the model as it is now and measures them again.
//!
//! Each is a read-only parameter too (#14145), measured at one place of the timeline: just after
//! the step [`KeptMeasurement::after`]. Only the steps after that one read it, so what a step
//! makes never changes the number it was made with. [`crate::Model::evaluate`] measures the ones
//! the design uses as it gets there ([`crate::measured_at`]); [`MeasuredNow`] holds what it found
//! beside the design, never in its file.

use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use crate::Document;
use crate::expr::{Kind, Value};
use crate::ids::ObjectId;

/// Most measurements a design keeps.
pub const MAX_MEASUREMENTS: usize = 1000;
/// Longest name a measurement may have (characters).
pub const MAX_MEASUREMENT_NAME_CHARS: usize = 128;
/// Most things one measurement measures: bodies, of which a mass can have many.
pub const MAX_ITEMS: usize = 1000;

/// A measurement kept with the design. The words a newer version may add (`value`, an item's
/// `type`) are read as text, so a design that holds one still opens and keeps it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KeptMeasurement {
    #[serde(deserialize_with = "crate::notes::read_numbered_note_id")]
    pub id: ObjectId,
    #[serde(default)]
    pub name: String,
    /// What is measured of the items: `distance`, `diameter` and so on (`measurement.add`).
    #[serde(default)]
    pub value: String,
    /// The things measured, in the order they were picked.
    #[serde(default)]
    pub items: Vec<MeasuredItem>,
    /// What `inertia` is taken about. None: the centre of mass.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<MeasuredAbout>,
    /// The read-only parameter it is in expressions (#14145). None: it can't be one, or an older
    /// version kept it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub param: Option<String>,
    /// The feature (by id) just after which the parameter is measured. None with a `param`: the
    /// step was deleted, and none came before it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<u64>,
    /// Show the current reading in the model view even after closing Measure.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub show_callout: bool,
    /// Top left as fractions of the available travel in the view. None until dragged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub callout_position: Option<[f32; 2]>,
}

/// A body in the source design of a link, before the import assigns local names.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MeasuredSource {
    pub maker: u64,
    pub body: String,
    pub path: Vec<u64>,
}

/// What the moments of inertia of a kept measurement are taken about, instead of the centre of
/// mass. Any other `type` is a newer version's.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MeasuredAbout {
    /// `point` (`at`), `axis` (the line through `at` along `along`), `item` (the straight edge or
    /// the round face `item`: its axis), `construction_point` or `construction_axis` (`feature`).
    #[serde(rename = "type")]
    pub kind: String,
    /// In the coordinates of the component measured (mm).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<[f64; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub along: Option<[f64; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item: Option<MeasuredItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub feature: Option<u64>,
}

/// What one number of a kept measurement is a number of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quantity {
    Kind(Kind),
    /// A moment of inertia, in g·mm².
    Inertia,
    /// A second moment of area, in mm⁴.
    AreaMoment,
}

impl Quantity {
    pub fn value(self, v: f64) -> Value {
        match self {
            Quantity::Kind(kind) => Value::of_kind(kind, v),
            Quantity::Inertia => Value::with_dims(v, [2, 0, 1]),
            Quantity::AreaMoment => Value::with_dims(v, [4, 0, 0]),
        }
    }

    /// The unit it is shown in for a design in `units`.
    pub fn unit(self, units: &str) -> String {
        let length = || crate::expr::unit_for_design(Kind::Length, units);
        match self {
            Quantity::Kind(kind) => crate::expr::unit_for_design(kind, units),
            Quantity::Inertia => format!("g·{}²", length()),
            Quantity::AreaMoment => format!("{}⁴", length()),
        }
    }

    /// `v` in [`Self::unit`].
    pub fn in_unit(self, v: Value, units: &str) -> f64 {
        let power = match self {
            Quantity::Kind(_) => return crate::expr::value_in_unit(v, &self.unit(units)),
            Quantity::Inertia => 2,
            Quantity::AreaMoment => 4,
        };
        let one = crate::expr::value_in_unit(Value::length(1.0), &crate::expr::unit_for_design(Kind::Length, units));
        (0..power).fold(v.v, |v, _| v * one)
    }
}

/// One number of a kept measurement: what it is called behind the measurement's own name
/// (`Balance.x`; empty for a measurement of a single number) and what it is.
pub type Part = (&'static str, Quantity);

const POSITION: [Part; 3] = [("x", Quantity::Kind(Kind::Length)), ("y", Quantity::Kind(Kind::Length)), ("z", Quantity::Kind(Kind::Length))];
const INERTIA: [Part; 6] = [
    ("xx", Quantity::Inertia),
    ("yy", Quantity::Inertia),
    ("zz", Quantity::Inertia),
    ("xy", Quantity::Inertia),
    ("yz", Quantity::Inertia),
    ("xz", Quantity::Inertia),
];
const PRINCIPAL: [Part; 3] = [("p1", Quantity::Inertia), ("p2", Quantity::Inertia), ("p3", Quantity::Inertia)];
const GYRATION: [Part; 3] = [("p1", Quantity::Kind(Kind::Length)), ("p2", Quantity::Kind(Kind::Length)), ("p3", Quantity::Kind(Kind::Length))];
const AREA_MOMENTS: [Part; 3] = [("xx", Quantity::AreaMoment), ("yy", Quantity::AreaMoment), ("xy", Quantity::AreaMoment)];

/// A face, an edge or a body a kept measurement measures.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MeasuredItem {
    /// `face`, `edge`, `body` or `component` (with everything in it).
    #[serde(rename = "type")]
    pub kind: String,
    /// The body in its own component, whatever its placements are called.
    pub body: String,
    /// The feature that made the body: finds it again after a rename.
    pub maker: u64,
    /// The lasting name of the face or edge (`model.faces`, `model.edges`); empty for a body.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// The point picked on it (one inside it, where others of its name are beside it), in the body's
    /// own coordinates (mm), so it stays on the body when its component moves, and where its `maker`
    /// put the body: before a Move in place or a move to another component.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<[f64; 3]>,
    /// The configuration that was active when it was picked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config: Option<String>,
    /// The body's component when it was picked (0: the design's root).
    #[serde(skip_serializing_if = "is_root")]
    pub component: u64,
    /// Which placement of the component: occurrence ids from the top. Empty at the root.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub path: Vec<u64>,
    /// That placement's name then, to say what is gone once it is deleted.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub placed: String,
    /// The source body was suppressed when its component became a link. Until it returns,
    /// `maker` identifies the import and `path` the placement of that link.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deferred: Option<MeasuredSource>,
    /// The body is gone and another body of the same feature was given its name since.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub gone: bool,
}

impl MeasuredItem {
    /// Bind a deferred pick to its unique local body. Import carries each source face under
    /// the same role as a linked canvas.
    pub fn resume_linked_body(&mut self, local: &str) {
        self.body = local.to_string();
        let linked = |name: &str| format!("F{}:{}", self.maker, crate::lineage::link_role(self.maker, name, 0));
        match self.kind.as_str() {
            "face" => self.name = linked(&self.name),
            "edge" => {
                let mut faces: Vec<_> = self.name.split('|').map(linked).collect();
                faces.sort_unstable();
                self.name = faces.join("|");
            }
            _ => {}
        }
        self.deferred = None;
    }
}

fn is_root(component: &u64) -> bool {
    *component == 0
}

impl KeptMeasurement {
    /// Whether `name` can name a measurement: 1 to [`MAX_MEASUREMENT_NAME_CHARS`] characters, not
    /// blank, on one line.
    pub fn name_is_valid(name: &str) -> bool {
        !name.trim().is_empty() && name.chars().count() <= MAX_MEASUREMENT_NAME_CHARS && !name.chars().any(char::is_control)
    }

    /// The things it measures, and the edge or face its inertia is about.
    pub fn all_items(&self) -> impl Iterator<Item = &MeasuredItem> {
        self.items.iter().chain(self.about.iter().filter_map(|a| a.item.as_ref()))
    }

    /// [`Self::all_items`], to change them.
    pub fn all_items_mut(&mut self) -> impl Iterator<Item = &mut MeasuredItem> {
        self.items.iter_mut().chain(self.about.iter_mut().filter_map(|a| a.item.as_mut()))
    }

    /// The numbers it measures (none: a newer version's word).
    pub fn parts(&self) -> &'static [Part] {
        const LENGTH: &[Part] = &[("", Quantity::Kind(Kind::Length))];
        const ANGLE: &[Part] = &[("", Quantity::Kind(Kind::Angle))];
        const AREA: &[Part] = &[("", Quantity::Kind(Kind::Area))];
        const VOLUME: &[Part] = &[("", Quantity::Kind(Kind::Volume))];
        const MASS: &[Part] = &[("", Quantity::Kind(Kind::Mass))];
        const ABOUT_AXIS: &[Part] = &[("", Quantity::Inertia)];
        match self.value.as_str() {
            "distance" | "center_distance" | "max_distance" | "diameter" | "radius" | "length" => LENGTH,
            "angle" => ANGLE,
            "area" | "surface_area" => AREA,
            "volume" => VOLUME,
            "mass" => MASS,
            "center_of_mass" | "center_of_volume" => &POSITION,
            "inertia" => match self.about.as_ref().map(|a| a.kind.as_str()) {
                None | Some("point" | "construction_point") => &INERTIA,
                Some("axis" | "item" | "construction_axis") => ABOUT_AXIS,
                Some(_) => &[],
            },
            "principal_moments" => &PRINCIPAL,
            "radii_of_gyration" => &GYRATION,
            "second_moments_of_area" => &AREA_MOMENTS,
            _ => &[],
        }
    }

    /// The names its numbers have in expressions, in the order of [`Self::parts`].
    pub fn param_names(&self) -> Vec<String> {
        let Some(param) = self.param.as_deref() else { return Vec::new() };
        self.parts().iter().map(|(part, _)| part_name(param, part)).collect()
    }

    /// Whether `name` is its parameter, or the name of one of its numbers.
    fn is_named(&self, name: &str) -> bool {
        let Some(rest) = self.param.as_deref().and_then(|p| name.strip_prefix(p)) else { return false };
        rest.is_empty() || rest.strip_prefix('.').is_some_and(|part| self.parts().iter().any(|(p, _)| *p == part))
    }

    /// Whether what its bodies weigh, or the components placed in what it measures, changes it.
    pub(crate) fn weighs(&self) -> bool {
        let physical = matches!(self.value.as_str(), "mass" | "center_of_mass" | "inertia" | "principal_moments" | "radii_of_gyration");
        physical || self.items.iter().any(|i| i.kind == "component")
    }

    /// Take the fixed point or axis its inertia is about along with the item measured first, whose
    /// component's coordinates it is in ([`MeasuredAbout::at`]): `delta` is from the ones of the
    /// component the item was in to those of the one it is in now.
    pub fn carry_about(&mut self, delta: &crate::Mat) {
        let Some(about) = self.about.as_mut().filter(|_| !crate::is_identity(delta)) else { return };
        about.at = about.at.map(|at| crate::apply_point(delta, at.into()).into());
        about.along = about.along.map(|along| crate::apply_vector(delta, along.into()).into());
    }

    /// Whether `other` gives the same numbers of the same model.
    pub(crate) fn measures_as(&self, other: &KeptMeasurement) -> bool {
        self.value == other.value && self.after == other.after && self.items == other.items && self.about == other.about
    }
}

/// `part` of the measurement whose parameter is `param`, in expressions.
pub(crate) fn part_name(param: &str, part: &str) -> String {
    if part.is_empty() { param.to_string() } else { format!("{param}.{part}") }
}

/// A kept measurement measured at its place of the timeline: its numbers in the order of its
/// [`KeptMeasurement::parts`] (mm, radians, grams), or why there is none.
pub type Gauged = std::result::Result<Vec<f64>, String>;

/// What a kept measurement was measured of, beside the model: the numbers stand while it measures
/// the same thing, its bodies are where their components had them and nothing weighs otherwise.
#[derive(Clone)]
pub(crate) struct MeasuredAs {
    kept: KeptMeasurement,
    bodies: Arc<BodyPlaces>,
    weights: Option<Arc<Weights>>,
}

/// What of one design the measurements of it follow beside the model, once something asked for it.
#[derive(Default)]
pub(crate) struct Beside {
    bodies: Option<Arc<BodyPlaces>>,
    weights: Option<Arc<Weights>>,
}

impl std::fmt::Debug for MeasuredAs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MeasuredAs").field("kept", &self.kept).field("weighs", &self.weights.is_some()).finish()
    }
}

impl MeasuredAs {
    /// `kept` in `doc`, whose `beside` is.
    pub(crate) fn of(doc: &Document, kept: &KeptMeasurement, beside: &mut Beside) -> MeasuredAs {
        let bodies = beside.bodies.get_or_insert_with(|| Arc::new(BodyPlaces::of(doc))).clone();
        let weights = kept.weighs().then(|| beside.weights.get_or_insert_with(|| Arc::new(Weights::of(doc))).clone());
        MeasuredAs { kept: kept.clone(), bodies, weights }
    }

    pub(crate) fn holds(&self, doc: &Document, kept: &KeptMeasurement) -> bool {
        self.kept.measures_as(kept) && self.bodies.hold(doc) && self.weights.as_ref().is_none_or(|w| w.hold(doc))
    }
}

/// The component of each body and where that has it, as the design keeps them beside the model: a
/// link read again can change them and no body.
struct BodyPlaces {
    components: BTreeMap<String, u64>,
    offsets: BTreeMap<String, crate::Mat>,
}

impl BodyPlaces {
    fn of(doc: &Document) -> BodyPlaces {
        BodyPlaces { components: doc.body_components.clone(), offsets: doc.body_offsets.clone() }
    }

    fn hold(&self, doc: &Document) -> bool {
        self.components == doc.body_components && self.offsets == doc.body_offsets
    }
}

/// What a kept mass follows and the shape of the model does not show: what the bodies weigh, and
/// which components are placed where. With [`BodyPlaces`].
pub(crate) struct Weights {
    materials: BTreeMap<String, String>,
    file_materials: BTreeMap<String, String>,
    user_materials: Vec<crate::UserMaterial>,
    massless_bodies: std::collections::BTreeSet<String>,
    body_masses: BTreeMap<String, f64>,
    components: crate::Components,
    occurrences: Vec<crate::Occurrence>,
    /// The ones that place nothing: a configuration or a suppressed pattern leaves them out.
    left_out: std::collections::BTreeSet<u64>,
}

impl Weights {
    fn of(doc: &Document) -> Weights {
        Weights {
            materials: doc.materials.clone(),
            file_materials: doc.file_materials.clone(),
            user_materials: doc.user_materials.clone(),
            massless_bodies: doc.massless_bodies.clone(),
            body_masses: doc.body_masses.clone(),
            components: doc.components.clone(),
            occurrences: doc.occurrences.clone(),
            left_out: doc.inactive_pattern_occurrences(),
        }
    }

    fn hold(&self, doc: &Document) -> bool {
        self.materials == doc.materials
            && self.file_materials == doc.file_materials
            && self.user_materials == doc.user_materials
            && self.massless_bodies == doc.massless_bodies
            && self.body_masses == doc.body_masses
            && (self.components.shared_with(&doc.components) || self.components == doc.components)
            && self.occurrences == doc.occurrences
            && self.left_out == doc.inactive_pattern_occurrences()
    }
}

/// What the kept measurements a design uses measured when it was evaluated last. Never saved, and
/// no part of what the design is: a copy of the design starts with the same numbers and goes its
/// own way. An entry stands only while its measurement still measures the same thing.
#[derive(Default)]
pub struct MeasuredNow(Mutex<Arc<BTreeMap<ObjectId, (MeasuredAs, Gauged)>>>);

impl MeasuredNow {
    fn all(&self) -> Arc<BTreeMap<ObjectId, (MeasuredAs, Gauged)>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.all().is_empty()
    }

    pub(crate) fn set(&self, found: BTreeMap<ObjectId, (MeasuredAs, Gauged)>) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Arc::new(found);
    }

    pub(crate) fn add(&self, found: impl IntoIterator<Item = (MeasuredAs, Gauged)>) {
        let mut held = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let held = Arc::make_mut(&mut *held);
        held.extend(found.into_iter().map(|(was, n)| (was.kept.id, (was, n))));
    }

    /// What `kept` of `doc` measured, when that was asked for.
    pub(crate) fn of(&self, doc: &Document, kept: &KeptMeasurement) -> Option<Gauged> {
        self.all().get(&kept.id).filter(|(was, _)| was.holds(doc, kept)).map(|(_, n)| n.clone())
    }
}

impl Clone for MeasuredNow {
    fn clone(&self) -> Self {
        MeasuredNow(Mutex::new(self.all()))
    }
}

impl PartialEq for MeasuredNow {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl std::fmt::Debug for MeasuredNow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("MeasuredNow").field(&self.all().len()).finish()
    }
}

/// `name` as a parameter is spelt: `Distance 1` is `Distance_1`.
fn param_spelling(name: &str) -> String {
    let mut out: String = name.trim().chars().map(|c| if c.is_alphanumeric() { c } else { '_' }).collect();
    if !out.starts_with(|c: char| c.is_alphabetic() || c == '_') {
        out.insert(0, '_');
    }
    while out.len() > MAX_PARAM_STEM {
        out.pop();
    }
    out
}

/// Longest start of a parameter's name made from a measurement's (bytes): a number still fits.
const MAX_PARAM_STEM: usize = 56;

impl Document {
    /// The parameter name for a measurement called `name`: its words joined with `_`, and a number
    /// behind them when something else has that name or it can't be a parameter's (`R` is a unit
    /// or a function, say). `own`: the measurement's present parameter, which is no obstacle.
    pub fn measured_param_name(&self, name: &str, own: Option<&str>) -> String {
        let stem = param_spelling(name);
        // (`Balance` is no free name either where a parameter is called `Balance.z`)
        let inside: HashSet<&str> = self.taken_names().filter_map(|n| n.split_once('.')).map(|(first, _)| first).collect();
        let free = |n: &str| Self::param_name_problem(n).is_none() && (own == Some(n) || !(self.name_taken(n) || inside.contains(n)));
        // More tries than there are names, so one of them is free.
        let tries = self.taken_names().count() + self.driven_names().count() + 2;
        (1..=tries).map(|n| if n == 1 { stem.clone() } else { format!("{stem}_{n}") }).find(|n| free(n)).unwrap_or(stem)
    }

    /// The kept measurement whose parameter is `name`, or one of whose numbers is (`Balance.x`).
    pub fn measured_param(&self, name: &str) -> Option<&KeptMeasurement> {
        self.measurements.iter().find(|m| m.is_named(name))
    }

    /// The kept measurements some expression of the design reads.
    pub fn measured_in_use(&self) -> Vec<&KeptMeasurement> {
        if self.measurements.iter().all(|m| m.param.is_none()) {
            return Vec::new();
        }
        let used = self.names_read_anywhere();
        let read = |m: &&KeptMeasurement| m.param.as_ref().is_some_and(|p| used.contains(p)) || m.param_names().iter().any(|p| used.contains(p));
        self.measurements.iter().filter(read).collect()
    }

    /// Whether the kept measurements the design uses measure the same things in `other`, under the
    /// same names.
    pub fn same_measured_inputs(&self, other: &Document) -> bool {
        self.measurements == other.measurements || {
            let (a, b) = (self.measured_in_use(), other.measured_in_use());
            a.len() == b.len() && a.iter().zip(&b).all(|(a, b)| a.param == b.param && a.measures_as(b))
        }
    }

    /// Whether what the design uses of its kept measurements follows something beside the model
    /// that is another one in `other`: a weight, or where a component has a body.
    pub(crate) fn measures_otherwise(&self, other: &Document) -> bool {
        if self.measurements.iter().all(|m| m.param.is_none()) {
            return false;
        }
        let used = self.measured_in_use();
        let elsewhere = self.body_components != other.body_components || self.body_offsets != other.body_offsets;
        (elsewhere && !used.is_empty()) || (used.iter().any(|m| m.weighs()) && !Weights::of(self).hold(other))
    }

    /// A deleted step takes no measurement with it: one measured after it is measured after the
    /// step before it now. `gone` are about to be deleted.
    pub(crate) fn move_measured_steps(&mut self, gone: &HashSet<u64>) {
        for m in &mut self.measurements {
            let Some(at) = m.after.filter(|id| gone.contains(id)).and_then(|id| self.features.iter().position(|f| f.id == id)) else { continue };
            m.after = self.features.iter().take(at).rev().find(|f| !gone.contains(&f.id)).map(|f| f.id);
        }
    }

    /// Kept measurements follow their body through `renames`, made at once: the feature that made
    /// each body, its old name and its new one. A body of the same old name that another feature
    /// made (suppressed now, say) keeps its measurements under that name. One of a body that is
    /// gone stays gone when another body its feature made takes the name: found by that name it
    /// would give that body's value. A body Convert to Sheet Metal remade is the sheet's feature's:
    /// one measured before that keeps the name it had, and is found by the step.
    pub fn rename_measured_bodies(&mut self, renames: &[(u64, String, String)]) {
        if self.measurements.is_empty() || renames.is_empty() {
            return;
        }
        let mut measurements = std::mem::take(&mut self.measurements);
        for item in measurements.iter_mut().flat_map(KeptMeasurement::all_items_mut) {
            if item.deferred.is_some() {
                continue;
            }
            let its = |maker: &u64| item.maker == *maker || item.maker == 0;
            if let Some((.., new)) = renames.iter().find(|(maker, old, _)| *old == item.body && its(maker)) {
                item.body.clone_from(new);
            } else if renames.iter().any(|(maker, _, new)| *new == item.body && its(maker)) {
                item.gone = true;
            }
        }
        self.measurements = measurements;
    }
}

/// The bodies of feature `maker` whose names, stored in `before` place by place, are others in
/// `after`: its bodies built again found theirs taken. As [`Document::rename_measured_bodies`]
/// takes them. A name that only moved to another place is no rename.
pub fn renamed_in_place(maker: u64, before: &[String], after: &[String]) -> Vec<(u64, String, String)> {
    let moved = |(old, new): &(&String, &String)| old != new && !old.is_empty() && !new.is_empty() && !after.contains(old) && !before.contains(new);
    before.iter().zip(after).filter(moved).map(|(old, new)| (maker, old.clone(), new.clone())).collect()
}
