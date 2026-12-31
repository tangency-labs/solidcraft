//! Kept measurements of what `component.properties` measures (#44982): a mass, a volume, a surface
//! area, a centre and the moments of inertia of bodies, or of a component with everything in it. The
//! numbers are those of [`properties::measure_bodies`], the one calculation of them.
//!
//! In the list they are in the design's coordinates, as Properties shows them. As a parameter they
//! are in the coordinates of the component measured, where its features are: components are placed
//! after every step.

use std::sync::Arc;

use serde_json::Value;
use solidcraft_doc::construct::ConstructGeom;
use solidcraft_doc::measurements::{KeptMeasurement, MeasuredAbout, MeasuredItem};
use solidcraft_doc::{Document, IDENTITY, ModelState, apply_point, apply_vector};
use solidcraft_kernel::api::record::Vec3;

use super::component::inertia_about::{About, AboutForm, PointRef, about_form};
use super::component::properties::{self, Measured, Placement};
use super::construct::{GeoForm, construction_feature, geo_form};
use super::measurements::{Scene, Stand};
use crate::schema::component::InertiaAbout;
use crate::schema::measurements::{MeasurementAbout, MeasurementValue as Measure};
use crate::{Result, Session};

/// The command an error names; the reasons are shown without it.
const CMD: &str = "measurement.list";

/// Whether `measure` of `items` is measured here, and not with `inspect.measure`: a volume of one
/// body is that command's too, and the same.
pub(super) fn is_physical(measure: Measure, items: &[MeasuredItem]) -> bool {
    match measure {
        Measure::Mass
        | Measure::SurfaceArea
        | Measure::CenterOfMass
        | Measure::CenterOfVolume
        | Measure::Inertia
        | Measure::PrincipalMoments
        | Measure::RadiiOfGyration => true,
        Measure::Volume => items.len() > 1 || items.iter().any(|i| i.kind == "component"),
        _ => false,
    }
}

/// Whether the number is one of a place, which goes with the placement of what is measured.
fn has_place(measure: Measure) -> bool {
    !matches!(measure, Measure::Mass | Measure::Volume | Measure::SurfaceArea)
}

/// What was measured of the items of one measurement: the next one of the same items, as the others
/// kept from Properties are, takes its numbers from there.
pub(super) struct Weighed {
    items: Vec<MeasuredItem>,
    about: Option<MeasuredAbout>,
    moments: bool,
    found: std::result::Result<Arc<Measured>, String>,
}

/// The numbers of `kept`, all of whose items stand in `scene`, in the order of its parts, and
/// whether they were read off the exact shapes.
pub(super) fn measure(scene: &Scene, kept: &KeptMeasurement, measure: Measure, stands: &[Stand]) -> std::result::Result<(Vec<f64>, bool), String> {
    let moments = matches!(measure, Measure::Inertia | Measure::PrincipalMoments | Measure::RadiiOfGyration);
    if scene.step && has_place(measure) && placed_inside(scene, kept) {
        return Err("it has placed components in it, and components are placed after every step of the timeline: only its mass, volume and surface area can be parameters".into());
    }
    let measured = weigh(scene, kept, moments, stands)?;
    let total = &measured.total;
    let none = |what: &str| format!("it has no {what}");
    let point = |p: Option<Vec3>, what: &str| p.map(|p| vec![p.x, p.y, p.z]).ok_or_else(|| none(what));
    let tensor = |t: Option<[[f64; 3]; 3]>| -> std::result::Result<Vec<f64>, String> {
        let [[xx, xy, xz], [_, yy, yz], [_, _, zz]] = t.ok_or_else(|| match total.inertia_omitted_bodies.as_slice() {
            [] => none("moment of inertia"),
            names => format!("the moment of inertia of {} is not known", quoted(names)),
        })?;
        Ok(vec![xx, yy, zz, xy, yz, xz])
    };
    let numbers = match measure {
        Measure::Mass => vec![total.mass_g],
        Measure::Volume => vec![total.volume_mm3],
        Measure::SurfaceArea => vec![total.area_mm2],
        Measure::CenterOfMass => point(total.center_of_mass, "centre of mass: its mass is 0")?,
        Measure::CenterOfVolume => point(total.center_of_volume, "centre of volume: its volume is 0")?,
        Measure::PrincipalMoments => {
            tensor(total.inertia_g_mm2)?;
            total.principal_moments_g_mm2.ok_or_else(|| none("principal moments"))?.to_vec()
        }
        Measure::RadiiOfGyration => {
            tensor(total.inertia_g_mm2)?;
            total.radii_of_gyration_mm.ok_or_else(|| none("radii of gyration"))?.to_vec()
        }
        Measure::Inertia => match &total.inertia_about {
            None => tensor(total.inertia_g_mm2)?,
            Some(InertiaAbout::Point { inertia_g_mm2, .. }) => tensor(*inertia_g_mm2)?,
            Some(InertiaAbout::Axis { moment_g_mm2, .. }) => {
                tensor(total.inertia_g_mm2)?;
                vec![moment_g_mm2.ok_or_else(|| none("moment of inertia"))?]
            }
        },
        _ => return Err("it is no property of a body".into()),
    };
    Ok((numbers, !moments || measured.exact_inertia))
}

fn quoted(names: &[String]) -> String {
    names.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ")
}

/// The component measured, where the design has it.
pub(super) fn root(kept: &KeptMeasurement) -> Option<&MeasuredItem> {
    kept.items.iter().find(|i| i.kind == "component")
}

fn placed_inside(scene: &Scene, kept: &KeptMeasurement) -> bool {
    root(kept).is_some_and(|root| scene.design().active_occurrences().any(|o| o.parent == root.component))
}

/// Measure the items of `kept`, unless another measurement of the same items did.
fn weigh(scene: &Scene, kept: &KeptMeasurement, moments: bool, stands: &[Stand]) -> std::result::Result<Arc<Measured>, String> {
    let mut held = scene.weighed.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(same) = held.iter().find(|w| w.items == kept.items && w.about == kept.about && (w.moments || !moments)) {
        return same.found.clone();
    }
    let found = weigh_now(scene, kept, moments, stands).map(Arc::new);
    held.push(Weighed { items: kept.items.clone(), about: kept.about.clone(), moments, found: found.clone() });
    found
}

fn weigh_now(scene: &Scene, kept: &KeptMeasurement, moments: bool, stands: &[Stand]) -> std::result::Result<Measured, String> {
    #[cfg(test)]
    super::measurements::TIMES_MEASURED.with(|c| c.set(c.get() + 1));
    let design = scene.design();
    let placements: Vec<Placement> = if let Some(root) = root(kept) {
        let path = if scene.step { Vec::new() } else { root.path.clone() };
        let world = scene.place(root.component, &path)?;
        properties::under(design, (root.component, path, world), true, CMD).map_err(|e| super::measurements::plain(&e))?
    } else {
        let mut placements: Vec<Placement> = Vec::new();
        for (body, component, path) in stands.iter().filter_map(|s| scene.stands_on(s)) {
            match placements.iter_mut().find(|p| p.path == path && p.component == component) {
                Some(p) => p.only.get_or_insert_default().push(body.to_string()),
                None => {
                    let world = scene.place(component, path)?;
                    placements.push(Placement { component, path: path.to_vec(), world, asked: path.len(), only: Some(vec![body.to_string()]) });
                }
            }
        }
        placements
    };
    let about = kept.about.as_ref().map(|about| line_or_point(design, scene, kept, about)).transpose()?;
    let bodies = root(kept).is_none().then_some(kept.items.len());
    let measured = properties::measure_bodies(design, &scene.own, placements, moments, about, CMD).map_err(|e| super::measurements::plain(&e))?;
    if let Some(why) = measured.warnings.first() {
        return Err(why.clone());
    }
    if bodies.is_some_and(|n| measured.bodies.len() < n) {
        return Err("one of its bodies is left out of the mass (`body.mass`)".into());
    }
    // (an open surface has an area, and nothing else that is measured here)
    if kept.value != "surface_area" {
        let open: Vec<String> = measured.bodies.iter().filter(|b| !b.closed).map(|b| b.name.clone()).collect();
        if !open.is_empty() && (bodies.is_some() || open.len() == measured.bodies.len()) {
            return Err(format!("{} {} no closed volume", quoted(&open), if open.len() == 1 { "has" } else { "have" }));
        }
    }
    if measured.bodies.is_empty() {
        return Err("there is no body in it".into());
    }
    Ok(measured)
}

/// The point or the line the moments are about, in the coordinates measured in.
fn line_or_point(doc: &Document, scene: &Scene, kept: &KeptMeasurement, about: &MeasuredAbout) -> std::result::Result<About, String> {
    let Some(first) = kept.items.first() else { return Err("it measures nothing".into()) };
    let frame = scene.place(first.component, &first.path)?;
    let point = |p: [f64; 3]| apply_point(&frame, Vec3::from(p));
    let line = |origin: Vec3, along: Vec3| {
        let direction = solidcraft_kernel::affine::unit_axis_direction(along.into(), solidcraft_geom::EPS);
        let direction = direction.filter(|_| origin.is_finite()).ok_or("the axis it is about has no direction")?;
        Ok(About::Axis { origin, direction: direction.into() })
    };
    let axis = |origin: Vec3, along: Vec3| line(apply_point(&frame, origin), apply_vector(&frame, along));
    match (about.kind.as_str(), about.at, about.along, &about.item, about.feature) {
        ("point", Some(at), ..) => Ok(About::Point(point(at))),
        ("axis", Some(at), Some(along), ..) => axis(at.into(), along.into()),
        ("item", .., Some(item), _) => {
            let (origin, along) = scene.axis_of(doc, item)?;
            line(origin, along)
        }
        ("construction_point" | "construction_axis", .., Some(feature)) => {
            let geom = scene.own.construct.iter().find(|c| c.feature == feature).map(|c| &c.geom);
            match geom {
                Some(ConstructGeom::Point(p)) => Ok(About::Point(point((*p).into()))),
                Some(ConstructGeom::Axis { origin, dir }) => axis(*origin, *dir),
                _ => Err(format!("{}, which it is about, is not in the model there", doc.feature_label(feature))),
            }
        }
        _ => Err("this version can't measure about that: update SolidCraft".into()),
    }
}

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
        Ok(Some(MeasuredAbout { kind: kind.into(), feature: Some(feature), ..Default::default() }))
    };
    let on_model = |edge: bool, at: Vec3, pick: &Value| -> Result<Option<MeasuredAbout>> {
        let body = pick.get("body").and_then(Value::as_str);
        let item = scene.item_at(s, edge, body, at, cmd)?;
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

/// The bodies of the component `item`, and of everything placed in it, by the names `state` has.
pub(super) fn bodies_in(doc: &Document, state: &ModelState, item: &MeasuredItem) -> Vec<String> {
    let inside: std::collections::HashSet<u64> =
        doc.placements_below(item.component, &[], IDENTITY).map(|all| all.into_iter().map(|(c, ..)| c).collect()).unwrap_or_default();
    state.bodies.iter().zip(doc.model_body_components(state)).filter(|(_, c)| inside.contains(c)).map(|(b, _)| b.name.to_string()).collect()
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
