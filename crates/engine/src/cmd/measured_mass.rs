//! What the moments of inertia of a kept measurement are about (#44982): how `measurement.add` takes
//! it, how the design keeps it and how `measurement.list` says it. They are measured by
//! [`solidcraft_doc::measured_mass`].

use serde_json::Value;
use solidcraft_doc::component_properties::About;
use solidcraft_doc::construct::ConstructGeom;
use solidcraft_doc::measured_at::Scene;
use solidcraft_doc::measured_mass::line_or_point;
use solidcraft_doc::measurements::{KeptMeasurement, MeasuredAbout, MeasuredItem};
use solidcraft_doc::{Document, apply_point, apply_vector};
use solidcraft_kernel::api::record::Vec3;

use super::component::inertia_about::{AboutForm, PointRef, about_form};
use super::construct::{GeoForm, construction_feature, geo_form};
use super::measurements::item_at;
use crate::schema::measurements::MeasurementAbout;
use crate::{Result, Session};

/// `about` as the design keeps it, for what `root` measures. `None`: the centre of mass.
pub(super) fn capture_about(s: &Session, scene: &Scene, root: &MeasuredItem, given: &Value, cmd: &str) -> Result<Option<MeasuredAbout>> {
    let bad = |why: &str| crate::params::bad(cmd, format!("`about`: {why}"));
    let Some(form) = about_form(given).map_err(|why| crate::params::bad(cmd, why))? else { return Ok(None) };
    let frame = scene.place(root.component, &root.path).map_err(|why| bad(&why))?;
    let back = solidcraft_kernel::affine::inverse(&frame).map_err(|e| bad(&e.to_string()))?;
    let point = |at: Vec3| -> Result<Option<MeasuredAbout>> {
        let at = apply_point(&back, at);
        at.is_finite()
            .then(|| MeasuredAbout { kind: "point".into(), at: Some(at.into()), ..Default::default() })
            .map(Some)
            .ok_or_else(|| bad("the point can't be kept"))
    };
    let construction = |feature: u64, kind: &str| -> Result<Option<MeasuredAbout>> {
        if s.doc.feature(feature).map(|f| f.component) != Some(root.component) {
            return Err(bad("the construction geometry must be in the component measured"));
        }
        // By its geometry: a point and an axis have another inertia, and a plane has none.
        let geom = scene.own.construct.iter().find(|c| c.feature == feature).map(|c| &c.geom);
        let (is_it, what) = match kind {
            "construction_point" => (matches!(geom, Some(ConstructGeom::Point(_))), "point"),
            _ => (matches!(geom, Some(ConstructGeom::Axis { .. })), "axis"),
        };
        if !is_it {
            let label = s.doc.feature_label(feature);
            let why = if geom.is_some() { format!("`{label}` is no construction {what}") } else { format!("`{label}` is not in the model now") };
            return Err(bad(&why));
        }
        Ok(Some(MeasuredAbout { kind: kind.into(), feature: Some(feature), ..Default::default() }))
    };
    let on_model = |edge: bool, at: Vec3, pick: &Value| -> Result<Option<MeasuredAbout>> {
        let body = pick.get("body").and_then(Value::as_str);
        let item = item_at(s, scene, edge, body, at, cmd)?;
        if (item.component, &item.path) != (root.component, &root.path) {
            return Err(bad("the edge or face must be on a body of the component measured, in the same placement"));
        }
        scene.axis_of(&s.doc, &item).map_err(|why| bad(&why))?;
        Ok(Some(MeasuredAbout { kind: "item".into(), item: Some(item), ..Default::default() }))
    };
    let lasting =
        "a corner, a sketch line and a component's origin have no lasting name for a measurement yet: put a construction point or axis there";
    match form {
        AboutForm::Point(at) | AboutForm::PointRef(PointRef::Fixed(at)) => point(at),
        AboutForm::PointRef(PointRef::Construction(feature)) => construction(feature, "construction_point"),
        AboutForm::PointRef(PointRef::Named(name)) => match construction_feature(s, name, "construction point", cmd)? {
            Some(f) => construction(f.id, "construction_point"),
            None => Err(bad(&format!("no construction point `{name}`"))),
        },
        AboutForm::PointRef(_) => Err(bad(lasting)),
        AboutForm::Axis(axis) => {
            let through = |origin: Vec3, along: Vec3| {
                let (at, along) = (apply_point(&back, origin), apply_vector(&back, along));
                Ok(Some(MeasuredAbout { kind: "axis".into(), at: Some(at.into()), along: Some(along.into()), ..Default::default() }))
            };
            if let Some(name) = axis.as_str() {
                return match name.trim().to_ascii_uppercase().as_str() {
                    "X" => through(Vec3::ZERO, Vec3::X),
                    "Y" => through(Vec3::ZERO, Vec3::Y),
                    "Z" => through(Vec3::ZERO, Vec3::Z),
                    _ => match construction_feature(s, name, "construction axis", cmd)? {
                        Some(f) => construction(f.id, "construction_axis"),
                        None => Err(bad(&format!("no axis `{name}`"))),
                    },
                };
            }
            match geo_form(axis) {
                Ok(GeoForm::Edge(at)) => return on_model(true, at, axis),
                Ok(GeoForm::Face(at)) => return on_model(false, at, axis),
                _ => {}
            }
            let vector = |key: &str| axis.get(key).and_then(crate::params::vec3);
            match (vector("dir"), axis.get("origin").is_none()) {
                (Some(dir), true) => through(Vec3::ZERO, dir),
                (Some(dir), false) => through(vector("origin").ok_or_else(|| bad("`origin` must be a point of numbers"))?, dir),
                (None, _) => Err(bad(lasting)),
            }
        }
    }
}

/// What the moments of `kept` are about, as its row says it: where the design shows it.
pub(super) fn about_row(doc: &Document, scene: &Scene, kept: &KeptMeasurement) -> MeasurementAbout {
    let mut row = MeasurementAbout { kind: "center_of_mass".into(), at: None, along: None, name: None, item: None };
    let Some(about) = &kept.about else { return row };
    row.kind.clone_from(&about.kind);
    row.name = about.feature.map(|f| doc.feature_label(f)).or_else(|| about.item.as_ref().map(|i| i.body.clone()));
    row.item = about.item.as_ref().map(|i| i.kind.clone());
    match line_or_point(doc, scene, kept, about) {
        Ok(About::Point(at)) => row.at = Some(at.into()),
        Ok(About::Axis { origin, direction }) => (row.at, row.along) = (Some(origin.into()), Some(direction.into())),
        // Why it has no number says why.
        Err(_) => {}
    }
    row
}
