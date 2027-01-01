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

use cad_values::Plane;

use crate::Document;
use crate::expr::{self, Kind, Value};
use crate::ids::ObjectId;
use crate::saved_sections::{SectionGeometry, SectionSupport};

/// Most measurements a design keeps.
pub const MAX_MEASUREMENTS: usize = 1000;
/// The value of a kept cut: the area where a plane cuts a body.
pub const CUT_AREA: &str = "cut_area";
/// Longest name a measurement may have (characters).
pub const MAX_MEASUREMENT_NAME_CHARS: usize = 128;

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
    /// The one or two things measured, in the order they were picked.
    #[serde(default)]
    pub items: Vec<MeasuredItem>,
    /// The plane that cuts the body, for a `cut_area` (#45318).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cut: Option<Box<MeasuredCut>>,
    /// The read-only parameter it is in expressions (#14145). None: it can't be one, or an older
    /// version kept it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub param: Option<String>,
    /// The feature (by id) just after which the parameter is measured. None with a `param`: the
    /// step was deleted, and none came before it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<u64>,
}

/// The plane a kept cut is in: a plane of the design, moved against its normal by `offset` as
/// `inspect.section` moves a cut.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MeasuredCut {
    /// The construction plane, face, axis or edge the plane follows. None: it stays where it is in
    /// the component of the body.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub support: Option<SectionSupport>,
    /// The plane before it is moved, in the coordinates of the support, or else of the component
    /// the body was picked in.
    pub plane: Plane,
    /// How far it is moved, with its unit or as an expression of parameters.
    pub offset: String,
}

impl MeasuredCut {
    /// The body of the face or edge the plane follows, as an item measured of it is kept (`None`: it
    /// follows none).
    pub fn support_body(&self) -> Option<MeasuredItem> {
        let on = self.support.as_ref().filter(|on| !matches!(on.geometry, SectionGeometry::Plane | SectionGeometry::Axis))?;
        let (body, maker) = (on.output.clone()?, on.feature);
        Some(MeasuredItem { kind: "body".into(), body, maker, component: on.component, path: on.path.clone(), ..Default::default() })
    }

    /// Take a plane that follows nothing along `by`, where its component's coordinates are others.
    pub fn take_along(&mut self, by: &crate::Mat) {
        if self.support.is_none()
            && !crate::is_identity(by)
            && let Some(plane) = crate::map_plane(by, &self.plane)
        {
            self.plane = plane;
        }
    }
}

/// A face, an edge or a body a kept measurement measures.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MeasuredItem {
    /// `face`, `edge` or `body`.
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
    /// The body is gone and another body of the same feature was given its name since.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub gone: bool,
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

    /// What the parameter is (`None`: a newer version's word).
    pub fn kind(&self) -> Option<Kind> {
        Some(match self.value.as_str() {
            "distance" | "center_distance" | "max_distance" | "diameter" | "radius" | "length" => Kind::Length,
            "angle" => Kind::Angle,
            "area" | CUT_AREA => Kind::Area,
            "volume" => Kind::Volume,
            _ => return None,
        })
    }

    /// Whether `other` gives the same number of the same model.
    pub(crate) fn measures_as(&self, other: &KeptMeasurement) -> bool {
        self.value == other.value && self.after == other.after && self.items == other.items && self.cut == other.cut
    }

    /// The names the distance of its cut reads.
    pub(crate) fn reads(&self) -> Vec<String> {
        self.cut.as_ref().map(|cut| expr::references(&cut.offset)).unwrap_or_default()
    }

    /// The placements it names: of each item, and of what its cut follows.
    pub fn paths_mut(&mut self) -> impl Iterator<Item = &mut Vec<u64>> {
        let support = self.cut.as_mut().and_then(|cut| cut.support.as_mut());
        self.items.iter_mut().map(|item| &mut item.path).chain(support.map(|support| &mut support.path))
    }
}

/// A kept measurement measured at its place of the timeline: the number (mm, radians, mm² or
/// mm³), or why there is none.
pub type Gauged = std::result::Result<f64, String>;

/// What the kept measurements a design uses measured when it was evaluated last. Never saved, and
/// no part of what the design is: a copy of the design starts with the same numbers and goes its
/// own way. An entry stands only while its measurement still measures the same thing.
#[derive(Default)]
pub struct MeasuredNow(Mutex<Arc<BTreeMap<ObjectId, (KeptMeasurement, Gauged)>>>);

impl MeasuredNow {
    fn all(&self) -> Arc<BTreeMap<ObjectId, (KeptMeasurement, Gauged)>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.all().is_empty()
    }

    pub(crate) fn set(&self, found: BTreeMap<ObjectId, (KeptMeasurement, Gauged)>) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Arc::new(found);
    }

    pub(crate) fn add(&self, found: impl IntoIterator<Item = (KeptMeasurement, Gauged)>) {
        let mut held = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let held = Arc::make_mut(&mut *held);
        held.extend(found.into_iter().map(|(kept, n)| (kept.id, (kept, n))));
    }

    /// What `kept` measured, when that was asked for.
    pub(crate) fn of(&self, kept: &KeptMeasurement) -> Option<Gauged> {
        self.all().get(&kept.id).filter(|(was, _)| was.measures_as(kept)).map(|(_, n)| n.clone())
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
        let free = |n: &str| Self::param_name_problem(n).is_none() && (own == Some(n) || !self.name_taken(n));
        // More tries than there are names, so one of them is free.
        let tries = self.taken_names().count() + self.driven_names().count() + 2;
        (1..=tries).map(|n| if n == 1 { stem.clone() } else { format!("{stem}_{n}") }).find(|n| free(n)).unwrap_or(stem)
    }

    /// The kept measurement whose parameter is `name`.
    pub fn measured_param(&self, name: &str) -> Option<&KeptMeasurement> {
        self.measurements.iter().find(|m| m.param.as_deref() == Some(name))
    }

    /// The kept measurements some expression of the design reads.
    pub fn measured_in_use(&self) -> Vec<&KeptMeasurement> {
        if self.measurements.iter().all(|m| m.param.is_none()) {
            return Vec::new();
        }
        let used = self.names_read_anywhere();
        self.measurements.iter().filter(|m| m.param.as_ref().is_some_and(|p| used.contains(p))).collect()
    }

    /// Whether the kept measurements the design uses measure the same things in `other`, under the
    /// same names.
    pub fn same_measured_inputs(&self, other: &Document) -> bool {
        let same = self.measurements == other.measurements || {
            let (a, b) = (self.measured_in_use(), other.measured_in_use());
            a.len() == b.len() && a.iter().zip(&b).all(|(a, b)| a.param == b.param && a.measures_as(b))
        };
        same && !self.cut_elsewhere(other)
    }

    /// Whether a cut the design uses can be another one in `other` because its component has the body
    /// elsewhere, as after an import read again: that is no part of the model.
    fn cut_elsewhere(&self, other: &Document) -> bool {
        let same = self.body_offsets == other.body_offsets && self.body_components == other.body_components;
        !same && self.measured_in_use().iter().any(|m| m.cut.is_some())
    }

    /// How far the plane of `cut` is moved now (mm). What the model measures is no part of it: that
    /// number would have to wait for the model, which may wait for this one.
    pub fn cut_distance(&self, cut: &MeasuredCut) -> std::result::Result<f64, String> {
        let mut pending = expr::references(&cut.offset);
        if !pending.is_empty() {
            let defined: BTreeMap<String, Vec<String>> =
                self.all_param_exprs().into_iter().map(|(name, e, _)| (name, expr::references(&e))).collect();
            let mut seen = HashSet::new();
            while let Some(name) = pending.pop() {
                if self.is_driven_param(&name) {
                    return Err(format!("the distance of its plane uses `{name}`, which is measured in the model"));
                }
                if seen.insert(name.clone()) {
                    pending.extend(defined.get(&name).into_iter().flatten().cloned());
                }
            }
        }
        self.eval(&cut.offset, Kind::Length).map_err(|e| format!("the distance of its plane can't be worked out: {e}"))
    }

    /// A deleted step takes no measurement with it: one measured after it is measured after the
    /// step before it now. `gone` are about to be deleted.
    pub(crate) fn move_measured_steps(&mut self, gone: &HashSet<u64>) {
        for m in &mut self.measurements {
            let Some(at) = m.after.filter(|id| gone.contains(id)).and_then(|id| self.features.iter().position(|f| f.id == id)) else { continue };
            m.after = self.features.iter().take(at).rev().find(|f| !gone.contains(&f.id)).map(|f| f.id);
        }
    }

    /// The number `kept` is in expressions, from what it measured.
    pub(crate) fn measured_value(kept: &KeptMeasurement, found: f64) -> Option<Value> {
        kept.kind().map(|k| Value::of_kind(k, found))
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
        for item in measurements.iter_mut().flat_map(|m| m.items.iter_mut()) {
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
